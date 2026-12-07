//! The complete FreeRDP backend. Qt sees JSON events and immutable pixel buffers.
//! All protocol callbacks execute on the session worker; only stop/certificate/input
//! cross threads, through Session's mutexes and atomics. Borrowed library buffers are
//! copied before publishing. No library pointer crosses into the QML bridge.
pub(crate) mod abi;
mod audio;
mod clipboard;
pub(crate) mod drive;
mod files;
mod image;
pub(crate) mod monitors;
mod pointer;
pub(crate) mod security;
#[cfg(test)]
mod tests;
use crate::{
    json::J,
    session::{Callbacks, Input, NativeError, Session},
};
use abi::*;
pub use image::Image;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr,
};
#[repr(C)]
pub struct Ui {
    pub event: extern "C" fn(*mut c_void, *const c_char, *const u8, usize),
}
#[repr(C)]
struct OwnedContext {
    common: ClientContext,
    runtime: *mut c_void,
}
struct Runtime<'a> {
    session: &'a Session,
    ui: &'a Ui,
    owner: *mut c_void,
    context: *mut Context,
    audio: Option<audio::Connection>,
    transport: Option<crate::transport::Session>,
    udp_active: bool,
    ping: crate::ping::Probe,
    traffic: crate::traffic::Meter,
    paint_pending: std::sync::atomic::AtomicBool,
    paint_ready: Option<std::sync::Arc<crate::native_graphics::client::Ready>>,
    clip: *mut Clip,
    display: *mut Display,
    files: Option<files::Files>,
    file_upload: Option<unsafe extern "C" fn(*mut Clip, *const FileRequest) -> u32>,
    file_download: Option<unsafe extern "C" fn(*mut Clip, *const FileRequest) -> u32>,
    local_text: String,
    local_image: Image,
    local_files: J,
    image_file_fallback: bool,
    native_drop: bool,
    native_drop_request: Option<(i32, i32)>,
    remote_text: Option<String>,
    remote_image: Image,
    remote_files: Vec<String>,
    text_echo: crate::clipboard::TextEcho,
    performance: u32,
    bitmap_cache: bool,
    security: security::Decisions,
    desktop_ready: bool,
    startup_clipboard: Option<(J, Vec<u8>)>,
    desktop_size: (i32, i32),
    load_channels: Option<unsafe extern "C" fn(*mut Instance) -> i32>,
    audio_mask: u8,
}
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}
unsafe fn runtime<'a>(context: *mut Context) -> *mut Runtime<'a> {
    unsafe { (*context.cast::<OwnedContext>()).runtime.cast() }
}
impl Runtime<'_> {
    unsafe fn emit(this: *mut Self, value: J, data: &[u8]) {
        unsafe {
            if value["event"].str() == "remoteClipboard" {
                if !(*this).desktop_ready {
                    // Qt accepts remote clipboard updates only in the connected
                    // state. Preserve the latest startup update until then.
                    (*this).startup_clipboard = Some((value, data.to_vec()));
                    return;
                }
                crate::clipboard::begin_publication(
                    value.has("text").then(|| value["text"].str()),
                    data.is_empty() && value["files"].arr().is_empty(),
                );
            }
            let json = CString::new(value.encode()).unwrap();
            ((*this).ui.event)((*this).owner, json.as_ptr(), data.as_ptr(), data.len());
        }
    }
    unsafe fn event(
        this: *mut Self,
        name: &str,
        fields: impl IntoIterator<Item = (&'static str, J)>,
    ) {
        unsafe {
            let mut map = fields
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect::<std::collections::BTreeMap<_, _>>();
            map.insert("event".into(), name.into());
            Runtime::emit(this, J::Object(map), &[]);
        }
    }
    unsafe fn policy(
        this: *mut Self,
        op: &str,
        fields: impl IntoIterator<Item = (&'static str, J)>,
    ) -> J {
        unsafe {
            let mut map = fields
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect::<std::collections::BTreeMap<_, _>>();
            map.insert("op".into(), op.into());
            (*this).session.call(&J::Object(map))
        }
    }
    unsafe fn initialize(
        this: *mut Self,
        args: *const c_char,
        password: *const c_char,
        host: *const c_char,
        performance: u32,
        bitmap_cache: bool,
    ) -> i32 {
        unsafe {
            let mut entry: Entry = zero();
            entry.Size = std::mem::size_of::<Entry>() as u32;
            entry.Version = RDP_CLIENT_INTERFACE_VERSION;
            entry.ContextSize = std::mem::size_of::<OwnedContext>() as u32;
            entry.ClientNew = Some(client_new);
            (*this).context = freerdp_client_context_new(&mut entry);
            if (*this).context.is_null() {
                return -1;
            }
            drive::install();
            (*(*this).context.cast::<OwnedContext>()).runtime = this.cast();
            let instance = (*(*this).context).instance;
            (*this).load_channels = (*instance).LoadChannels;
            (*instance).LoadChannels = Some(load_channels);
            *(*this).session.context.lock().unwrap() = (*this).context;
            let arguments = text(args)
                .split('\n')
                .map(|s| CString::new(s).unwrap())
                .collect::<Vec<_>>();
            let mut argv = arguments
                .iter()
                .map(|s| s.as_ptr().cast_mut())
                .collect::<Vec<_>>();
            (*this).audio_mask = arguments.iter().fold(0, |mask, a| {
                mask | match a.as_bytes() {
                    b"/microphone" => 1,
                    b"/sound" => 2,
                    _ => 0,
                }
            });
            let settings = (*(*this).context).settings;
            let parsed = freerdp_client_settings_parse_command_line(
                settings,
                argv.len() as i32,
                argv.as_mut_ptr(),
                0,
            );
            let mut valid = parsed == 0;
            valid &= crate::native_graphics::client::register(settings);
            valid &= freerdp_settings_set_bool(settings, FreeRDP_RdpSecurity, 1) != 0;
            let initial = (*this).session.initial.lock().unwrap().clone();
            crate::interaction::layout(&initial);
            if !initial["monitors"].arr().is_empty() {
                valid &= monitors::configure(settings, &initial);
            }
            for (key, value) in [
                (FreeRDP_Password, password),
                (FreeRDP_CertificateName, host),
            ] {
                valid &= freerdp_settings_set_string(settings, key, value) != 0;
            }
            if freerdp_settings_get_bool(settings, FreeRDP_GatewayEnabled) != 0 {
                valid &=
                    freerdp_settings_set_string(settings, FreeRDP_GatewayPassword, password) != 0;
            }
            valid &= freerdp_settings_set_uint32(settings, FreeRDP_TcpConnectTimeout, 10000) != 0;
            valid &= freerdp_settings_set_uint32(
                settings,
                FreeRDP_LargePointerFlag,
                LARGE_POINTER_FLAG_96x96 | LARGE_POINTER_FLAG_384x384,
            ) != 0;
            for (key, value) in [
                (FreeRDP_SoftwareGdi, 1),
                (FreeRDP_UnicodeInput, 1),
                (FreeRDP_CertificateCallbackPreferPEM, 1),
                (FreeRDP_HasHorizontalWheel, 1),
                (FreeRDP_HasExtendedMouseEvent, 1),
                (FreeRDP_HasRelativeMouseEvent, 1),
                (FreeRDP_AsyncUpdate, 0),
                (FreeRDP_AsyncChannels, 0),
                (FreeRDP_GatewayUseSameCredentials, 1),
            ] {
                valid &= freerdp_settings_set_bool(settings, key, value) != 0;
            }
            (*this).performance = performance;
            (*this).bitmap_cache = bitmap_cache;
            valid &= performance_settings(settings, performance, bitmap_cache);
            if valid {
                Runtime::inputs(this);
            }
            if valid {
                0
            } else if parsed != 0 {
                parsed
            } else {
                -1
            }
        }
    }
    unsafe fn cleanup(this: *mut Self) {
        unsafe {
            (*this).desktop_ready = false;
            crate::interaction::relative_supported(false);
            (*this).startup_clipboard = None;
            Runtime::event(this, "fileClipboard", [("available", false.into())]);
            Runtime::event(this, "clipboard", [("available", false.into())]);
            Runtime::event(
                this,
                "display",
                [("available", false.into()), ("count", 0.into())],
            );
            (*this).files = None;
            if let Some(audio) = &(*this).audio { audio.stop(); }
            if !(*this).context.is_null() {
                freerdp_disconnect((*(*this).context).instance);
            }
            (*this).audio = None;
            (*this).transport = None;
            let mut context = (*this).session.context.lock().unwrap();
            *context = ptr::null_mut();
            if !(*this).context.is_null() {
                freerdp_client_context_free((*this).context);
                (*this).context = ptr::null_mut();
            }
            (*this).clip = ptr::null_mut();
            (*this).display = ptr::null_mut();
            (*this).file_upload = None;
            (*this).file_download = None;
            (*this).text_echo.clear();
            (*this).native_drop = false;
            (*this).native_drop_request = None;
            crate::clipboard::clear_publication();
            crate::memory::release_unused();
        }
    }
    unsafe fn step(this: *mut Self) -> i32 {
        unsafe {
            if (*this).context.is_null() || freerdp_shall_disconnect_context((*this).context) != 0 {
                return 0;
            }
            let mut handles = [ptr::null_mut(); 64];
            let count = freerdp_get_event_handles((*this).context, handles.as_mut_ptr(), 61);
            let ready = crate::native_graphics::client::ready((*this).context);
            let mut total = count + u32::from(ready.is_some());
            if let Some(ready) = &ready {
                if count < 64 {
                    handles[count as usize] = ready.handle();
                }
            }
            if let Some(paint) = &(*this).paint_ready {
                if total < 64 {
                    handles[total as usize] = paint.handle();
                    total += 1;
                }
            }
            let udp_ready=(*this).transport.as_ref().and_then(|t|t.ready());
            if let Some(ready)=&udp_ready {
                if total<64 {handles[total as usize]=ready.handle();total+=1;}
            }
            if count == 0
                || count > 61
                || WaitForMultipleObjects(total, handles.as_ptr(), 0, 10) == u32::MAX
            {
                return -1;
            }
            let checked_at = crate::cadence::trace_enabled().then(std::time::Instant::now);
            let checked = freerdp_check_event_handles((*this).context);
            if let Some(at) = checked_at {
                let ms = at.elapsed().as_secs_f64() * 1000.0;
                if ms > 20.0 { crate::cadence::trace("tcp_dispatch_wait", 0, ms, 0.0); }
            }
            if checked != 0 {
                let polled_at = crate::cadence::trace_enabled().then(std::time::Instant::now);
                let transport_failed = (*this).transport.as_ref().is_some_and(|t| !t.poll(true));
                if let Some(at) = polled_at {
                    let ms = at.elapsed().as_secs_f64() * 1000.0;
                    if ms > 20.0 { crate::cadence::trace("udp_dispatch_wait", 0, ms, 0.0); }
                }
                if transport_failed {
                    freerdp_set_last_error_ex(
                        (*this).context,
                        FREERDP_ERROR_CONNECT_TRANSPORT_FAILED,
                        c"fnrdp_udp".as_ptr(),
                        c"src/transport".as_ptr(),
                        0,
                    );
                    return 2;
                }
                let udp = (*this).transport.as_ref().is_some_and(|t| t.active());
                if (*this).udp_active != udp {
                    (*this).udp_active = udp;
                    Runtime::event(this, "transport", [("udp", udp.into())]);
                }
                // Consume a server's final ErrorInfo before late input or RTT
                // writes can turn an intentional disconnect into a broken pipe.
                Runtime::inputs(this);
                // One TCP read can decode hundreds of legacy tiles. Copy the
                // complete desktop once, after decoding, rather than once per
                // tile. The public update lock also protects GFX worker paints.
                rdp_update_lock((*(*this).context).update);
                if let Some(ready) = &(*this).paint_ready {
                    ready.reset();
                }
                if (*this)
                    .paint_pending
                    .swap(false, std::sync::atomic::Ordering::AcqRel)
                    && !crate::native_graphics::client::active((*this).context)
                {
                    Runtime::publish(this);
                }
                rdp_update_unlock((*(*this).context).update);
                if let Some(frame) = crate::native_graphics::client::take_frame((*this).context) {
                    let id = frame.id;
                    *(*this).session.pixels.lock().unwrap() = crate::session::Frame {
                        width: frame.width as i32,
                        height: frame.height as i32,
                        stride: frame.width as i32 * 4,
                        pixels: Vec::new(),
                        images: frame.images,
                    };
                    if (*this).session.frame(true) {
                        Runtime::event(this, "frame", []);
                    }
                    crate::native_graphics::client::acknowledge((*this).context, id);
                }
                Runtime::sample_network(this, &handles[..count as usize]);

                1
            } else {
                2
            }
        }
    }
    unsafe fn inputs(this: *mut Self) {
        unsafe {
            while let Some(Input { kind, value, data }) = (*this).session.pop() {
                let input = (*(*this).context).input;
                let x = value["x"].int() as i32;
                let y = value["y"].int() as i32;
                match kind {
                    12 => {
                        freerdp_input_send_synchronize_event(input, value["code"].int() as u32);
                    }
                    0 => {
                        if std::env::var_os("FNRDP_TRACE_KEYS").is_some() {
                            eprintln!(
                                "Rust forwarded key: scan {:#x}; down {}",
                                value["code"].int(),
                                value["down"].bool()
                            );
                        }
                        freerdp_input_send_keyboard_event_ex(
                            input,
                            value["down"].bool() as i32,
                            value["repeat"].bool() as i32,
                            value["code"].int() as u32,
                        );
                    }
                    1 => {
                        for c in value["text"].str().encode_utf16() {
                            freerdp_input_send_unicode_keyboard_event(input, 0, c);
                            freerdp_input_send_unicode_keyboard_event(
                                input,
                                KBD_FLAGS_RELEASE as u16,
                                c,
                            );
                        }
                    }
                    2 => {
                        let flags = value["code"].int() as u32;
                        if flags & crate::input::RELATIVE_MOUSE != 0 {
                            if freerdp_settings_get_bool(
                                (*(*this).context).settings,
                                FreeRDP_HasRelativeMouseEvent,
                            ) != 0
                            {
                                freerdp_input_send_rel_mouse_event(
                                    input,
                                    flags as u16,
                                    x.clamp(-32767, 32767) as i16,
                                    y.clamp(-32767, 32767) as i16,
                                );
                            }
                            continue;
                        }
                        let send = if flags & crate::input::EXTENDED_MOUSE != 0 {
                            freerdp_input_send_extended_mouse_event
                        } else {
                            freerdp_input_send_mouse_event
                        };
                        send(input, flags as u16, x as u16, y as u16);
                    }
                    3 => {
                        Runtime::policy(
                            this,
                            "display-single",
                            [("width", x.into()), ("height", y.into())],
                        );
                    }
                    6 => {
                        Runtime::policy(
                            this,
                            "display-layout",
                            [("screens", value["screens"].clone())],
                        );
                    }
                    4 | 5 => {
                        if !Runtime::policy(this, "clipboard-enabled", [])["enabled"].bool() {
                            continue;
                        }
                        let text_only =
                            kind == 4 && data.is_empty() && value["files"].arr().is_empty();
                        let publication_echo =
                            crate::clipboard::local_publication(value["text"].str(), text_only);
                        if publication_echo
                            || (kind == 4
                                && (*this).text_echo.local(value["text"].str(), text_only))
                        {
                            if std::env::var_os("FNRDP_TRACE").is_some() {
                                eprintln!(
                                    "Rust clipboard: suppressed text echo or publication rollback"
                                );
                            }
                            continue;
                        }
                        if kind == 5
                            && (!(*this).files.as_ref().is_some_and(|f| f.available())
                                || crate::files::local_uris(&value["files"], false).is_err())
                        {
                            continue;
                        }
                        Runtime::policy(
                            this,
                            "clipboard-local",
                            if kind == 5 {
                                vec![("x", x.into()), ("y", y.into())]
                            } else {
                                vec![]
                            },
                        );
                        (*this).local_text = value["text"].str().into();
                        (*this).native_drop_request =
                            (kind == 5 && (*this).native_drop).then_some((x, y));
                        (*this).local_image = Image::new(
                            value["width"].int() as i32,
                            value["height"].int() as i32,
                            &data,
                        );
                        (*this).local_files = value["files"].clone();
                        (*this).image_file_fallback = false;
                        if let Some(f) = &mut (*this).files {
                            f.prepare(&(*this).local_files);
                            f.local_changed();
                        }
                        (*this).remote_text = None;
                        (*this).remote_image = Image::default();
                        (*this).remote_files.clear();
                        Runtime::announce(this);
                    }
                    7 => {
                        Runtime::policy(
                            this,
                            "runtime-option",
                            [
                                ("key", value["text"].clone()),
                                ("enabled", value["down"].clone()),
                            ],
                        );
                        if value["text"].str() == "clipboard" && !value["down"].bool() {
                            (*this).text_echo.clear();
                            crate::clipboard::clear_publication();
                            (*this).local_text.clear();
                            (*this).local_image = Image::default();
                            (*this).local_files = J::Null;
                            (*this).remote_text = None;
                            (*this).remote_image = Image::default();
                            (*this).remote_files.clear();
                            if let Some(f) = &(*this).files {
                                f.local_changed();
                                f.remote_changed();
                            }
                            Runtime::announce(this);
                        }
                    }
                    _ => {}
                }
            }
            let pending = Runtime::policy(this, "display-take", []);
            if pending.has("error") {
                Runtime::event(
                    this,
                    "monitorError",
                    [("message", pending["error"].clone())],
                );
                return;
            }
            if !(*this).display.is_null() && pending.has("monitors") {
                let layout = monitors::build(&pending["monitors"]);
                crate::interaction::layout(&layout);
                let defs = monitors::definitions(&layout);
                let mut controls = monitors::controls(&defs);
                if defs.is_empty()
                    || (*(*this).display).SendMonitorLayout.is_none_or(|send| {
                        send(
                            (*this).display,
                            controls.len() as u32,
                            controls.as_mut_ptr(),
                        ) != 0
                    })
                {
                    Runtime::event(this, "monitorError",[("message","The server rejected the monitor arrangement. Using the primary monitor.".into())]);
                } else {
                    let settings = (*(*this).context).settings;
                    freerdp_settings_set_bool(
                        settings,
                        FreeRDP_UseMultimon,
                        (defs.len() > 1) as i32,
                    );
                    freerdp_settings_set_monitor_def_array_sorted(
                        settings,
                        defs.as_ptr(),
                        defs.len(),
                    );
                }
            }
        }
    }
    unsafe fn sample_network(this: *mut Self, handles: &[*mut c_void]) {
        unsafe {
            if !(*this).session.network_due() {
                return;
            }
            let mut samples = Vec::new();
            let mut peer = None;
            let (mut sent, mut received) = (0u64, 0u64);
            let mut counted = std::collections::BTreeSet::new();
            for handle in handles {
                let fd = GetEventFileDescriptor(*handle);
                let mut info: TcpInfo = zero();
                let mut size = std::mem::size_of::<TcpInfo>() as u32;
                if fd >= 0
                    && getsockopt(fd, 6, 11, (&mut info as *mut TcpInfo).cast(), &mut size) == 0
                {
                    if info.tcpi_state == 1 && counted.insert(fd)
                        && size as usize >= std::mem::offset_of!(TcpInfo, tcpi_bytes_sent) + 8
                    {
                        sent = sent.saturating_add(info.tcpi_bytes_sent);
                        received = received.saturating_add(info.tcpi_bytes_received);
                    }
                    if info.tcpi_state == 1 && peer.is_none() {
                        let socket = std::mem::ManuallyDrop::new(
                            <std::net::TcpStream as std::os::fd::FromRawFd>::from_raw_fd(fd));
                        peer = socket.peer_addr().ok();
                    }
                    samples.push(J::obj([
                        ("established", (info.tcpi_state == 1).into()),
                        ("rttUs", (info.tcpi_rtt as i64).into()),
                        ("ackAgeMs", (info.tcpi_last_ack_recv as i64).into()),
                    ]));
                }
            }
            let tcp = J::Array(samples);
            if let Some((udp_sent, udp_received)) = (*this).transport.as_ref().and_then(|t| t.traffic()) {
                sent = sent.saturating_add(udp_sent);
                received = received.saturating_add(udp_received);
            }
            (*this).traffic.sample(std::time::Instant::now(), sent, received);
            let mut value = Runtime::policy(this, "network-sample", [("tcp", tcp.clone())]);
            // RDP response callbacks can wait behind host graphics work. Prefer
            // independent echo timing; retain RDP when echo is blocked, without
            // opening extra probe connections to an autodetect-capable server.
            if let Some(latency) = peer.and_then(|peer| (*this).ping.sample(peer, !value["measuredByRdp"].bool()))
            {
                value = Runtime::policy(this, "network-sample", [("tcp", tcp), ("pingMs", latency.into())]);
            }
            if let J::Object(fields) = &mut value {
                fields.insert(
                    "transport".into(),
                    if (*this).udp_active {
                        "TCP + UDP (TLS)".into()
                    } else {
                        "TCP".into()
                    },
                );
            }
            Runtime::event(this, "network", [("value", value)]);
        }
    }
    unsafe fn publish(this: *mut Self) {
        unsafe {
            let gdi = &*(*(*this).context).gdi;
            let size = (gdi.stride as usize).checked_mul(gdi.height.max(0) as usize);
            if gdi.width <= 0
                || gdi.height <= 0
                || gdi.stride < (gdi.width as u32).saturating_mul(4)
                || size.is_none_or(|s| s > 512 * 1024 * 1024)
                || gdi.primary_buffer.is_null()
            {
                return;
            }
            *(*this).session.pixels.lock().unwrap() = crate::session::Frame {
                width: gdi.width,
                height: gdi.height,
                stride: gdi.stride as i32,
                pixels: std::slice::from_raw_parts(gdi.primary_buffer, size.unwrap()).to_vec(),
                images: Vec::new(),
            };
            if (*this).session.frame(true) {
                Runtime::event(this, "frame", []);
            }
        }
    }
}
pub fn run(session: &Session, owner: *mut c_void, ui: &Ui) {
    let _recovery_binding = session.bind_recovery();
    crate::traffic::reset();
    let runtime = Box::into_raw(Box::new(Runtime {
        session,
        ui,
        owner,
        context: ptr::null_mut(),
        audio: None,
        transport: None,
        udp_active: false,
        ping: crate::ping::Probe::default(),
        traffic: crate::traffic::Meter::default(),
        paint_pending: std::sync::atomic::AtomicBool::new(false),
        paint_ready: crate::native_graphics::client::Ready::new(),
        clip: ptr::null_mut(),
        display: ptr::null_mut(),
        files: None,
        file_upload: None,
        file_download: None,
        local_text: String::new(),
        local_image: Image::default(),
        local_files: J::Null,
        image_file_fallback: false,
        native_drop: false,
        native_drop_request: None,
        remote_text: None,
        remote_image: Image::default(),
        remote_files: vec![],
        text_echo: crate::clipboard::TextEcho::default(),
        performance: 0,
        bitmap_cache: true,
        security: security::Decisions::default(),
        desktop_ready: false,
        startup_clipboard: None,
        desktop_size: (0, 0),
        load_channels: None,
        audio_mask: 0,
    }));
    let callbacks = Callbacks {
        initialize: |p, a, pw, h, perf, cache| unsafe {
            Runtime::initialize(p.cast::<Runtime>(), a, pw, h, perf, cache)
        },
        connect: |p| unsafe {
            let r = p.cast::<Runtime>();
            let started = std::time::Instant::now();
            let connected =
                !(*r).context.is_null() && freerdp_connect((*(*r).context).instance) != 0;
            if !(*r).context.is_null() && std::env::var_os("FNRDP_TRACE").is_some() {
                let protocol =
                    freerdp_settings_get_uint32((*(*r).context).settings, FreeRDP_SelectedProtocol);
                eprintln!(
                    "Rust negotiation: protocol {protocol}; connected {connected}; attempt {} ms",
                    started.elapsed().as_millis()
                );
            }
            connected
        },
        step: |p| unsafe { Runtime::step(p.cast::<Runtime>()) },
        reconnect: |p| unsafe {
            let r = p.cast::<Runtime>();
            // PreConnect is skipped during in-place recovery. RetryDialog
            // rearms the public I/O hooks for each individual connection attempt.
            (*r).audio = None;
            (*r).transport = None;
            (*r).udp_active = false;
            Runtime::event(r, "transport", [("udp", false.into())]);
            !(*r).context.is_null()
                && client_auto_reconnect_ex((*(*r).context).instance, Some(reconnect_check)) != 0
        },
        retry_secret: |p| unsafe {
            let r = p.cast::<Runtime>();
            if (*r).context.is_null() {
                return Vec::new();
            }
            let password = freerdp_settings_get_string((*(*r).context).settings, FreeRDP_Password);
            if password.is_null() {
                Vec::new()
            } else {
                CStr::from_ptr(password).to_bytes().to_vec()
            }
        },
        error: |p| unsafe {
            let r = p.cast::<Runtime>();
            let code = if (*r).context.is_null() {
                0
            } else {
                let reason = freerdp_error_info((*(*r).context).instance);
                if reason != 0 {
                    0x10000 | reason
                } else {
                    freerdp_get_last_error((*r).context)
                }
            };
            let protocol = if (*r).context.is_null() {
                0
            } else {
                freerdp_settings_get_uint32((*(*r).context).settings, FreeRDP_SelectedProtocol)
            };
            let authentication = [
                FREERDP_ERROR_AUTHENTICATION_FAILED,
                FREERDP_ERROR_CONNECT_LOGON_FAILURE,
                FREERDP_ERROR_CONNECT_WRONG_PASSWORD,
            ]
            .contains(&code);
            // HYBRID_EX can be falsely advertised by TLS/PAM servers. For the
            // other modes, a rejected sign-in is not a protocol incompatibility.
            let compatibility_retry = !(*r).session.stopped()
                && (protocol == 8 || !authentication)
                && (*r).security.compatibility_retry(protocol, code);
            if code != 0 && std::env::var_os("FNRDP_TRACE").is_some() {
                eprintln!(
                    "Rust negotiation: selected protocol {protocol}; error {code:#x}; compatibility retry {compatibility_retry}"
                );
            }
            NativeError {
                code,
                protocol,
                authentication,
                compatibility_retry,
                transport_retry: !(*r).session.stopped() && (*r).security.transport_retry(code),
                message: freerdp_get_last_error_string(code),
                name: freerdp_get_last_error_name(code),
            }
        },
        cleanup: |p| unsafe { Runtime::cleanup(p.cast::<Runtime>()) },
        status: |p, s, m| unsafe {
            let r = p.cast::<Runtime>();
            if text(s) == "connected" && !(*r).context.is_null() {
                (*r).session
                    .set_selected_security_protocol(freerdp_settings_get_uint32(
                        (*(*r).context).settings,
                        FreeRDP_SelectedProtocol,
                    ));
            }
            Runtime::event(
                r,
                "status",
                [("state", text(s).into()), ("message", text(m).into())],
            );
            if text(s) == "connected" {
                (*r).desktop_ready = true;
                if let Some((value, data)) = (*r).startup_clipboard.take() {
                    Runtime::emit(r, value, &data);
                }
            }
        },
        rejected: |p| unsafe {
            Runtime::event(p.cast::<Runtime>(), "credentialsRejected", []);
        },
    };
    session.run(runtime.cast(), &callbacks);
    crate::traffic::reset();
    unsafe {
        drop(Box::from_raw(runtime));
    }
}
unsafe extern "C" fn reconnect_check(instance: *mut Instance) -> i32 {
    unsafe {
        let session = &(*runtime((*instance).context)).session;
        if session.stopped() {
            // FreeRDP's helper logs a false return but does not end its retry loop.
            // Reassert the abort across reconnect attempts that reset abort state.
            session.stop();
        }
        1
    }
}
unsafe extern "C" fn retry_connection(
    instance: *mut Instance,
    what: *const c_char,
    current: usize,
    userarg: *mut c_void,
) -> isize {
    unsafe {
        let r = runtime((*instance).context);
        if (*r).session.stopped() {
            return -1;
        }
        let delay = client_common_retry_dialog(instance, what, current, userarg);
        if what.is_null() || CStr::from_ptr(what).to_bytes() != b"connection" {
            return delay;
        }
        // Own the backoff so Cancel wakes it immediately. FreeRDP otherwise sleeps
        // without checking cancellation after an unsuccessful reconnect attempt.
        if delay < 0 || (current > 0 && !(*r).session.wait_for_reconnect_retry(
            std::time::Duration::from_millis(delay as u64),
        )) {
            return -1;
        }
        if delay >= 0 && !what.is_null() && CStr::from_ptr(what).to_bytes() == b"connection" {
            let ctx = (*instance).context;
            let r = runtime(ctx);
            if (*r).session.stopped() {
                return -1;
            }
            (*r).audio = None;
            (*r).transport = None;
            (*r).transport = crate::transport::Session::client(ctx);
            (*r).audio = audio::Connection::attach(ctx);
        }
        0
    }
}
pub unsafe fn performance_settings(settings: *mut c_void, requested: u32, cache: bool) -> bool {
    unsafe {
        let fields = [
            (FreeRDP_DisableWallpaper, 1),
            (FreeRDP_DisableFullWindowDrag, 2),
            (FreeRDP_DisableMenuAnims, 4),
            (FreeRDP_DisableThemes, 8),
            (FreeRDP_AllowFontSmoothing, 0x80),
        ];
        for (key, bit) in fields {
            if freerdp_settings_set_bool(settings, key, ((requested & bit) != 0) as i32) == 0 {
                return false;
            }
        }
        if freerdp_settings_set_bool(settings, FreeRDP_BitmapCachePersistEnabled, cache as i32) == 0
        {
            return false;
        }
        freerdp_performance_flags_make(settings);
        freerdp_settings_get_uint32(settings, FreeRDP_PerformanceFlags) & 0x8f == requested
    }
}
unsafe extern "C" fn client_new(instance: *mut Instance, _: *mut Context) -> i32 {
    unsafe {
        (*instance).PreConnect = Some(pre_connect);
        (*instance).PostConnect = Some(post_connect);
        (*instance).PostDisconnect = Some(post_disconnect);
        (*instance).RetryDialog = Some(retry_connection);
        (*instance).VerifyCertificateEx = Some(certificate);
        (*instance).VerifyChangedCertificateEx = Some(changed_certificate);
        (*instance).AuthenticateEx = Some(authenticate);
        1
    }
}
unsafe extern "C" fn pre_connect(instance: *mut Instance) -> i32 {
    unsafe {
        let ctx = (*instance).context;
        let r = runtime(ctx);
        freerdp_settings_set_bool((*ctx).settings, FreeRDP_NSCodec, 1);
        freerdp_settings_set_bool((*ctx).settings, FreeRDP_SurfaceCommandsEnabled, 1);
        if !performance_settings((*ctx).settings, (*r).performance, (*r).bitmap_cache) {
            return 0;
        }
        (*r).audio = None;
        (*r).transport = None;
        (*r).paint_pending
            .store(false, std::sync::atomic::Ordering::Release);
        if let Some(ready) = &(*r).paint_ready {
            ready.reset();
        }
        (*r).udp_active = false;
        (*r).transport = crate::transport::Session::client(ctx);
        (*r).audio = audio::Connection::attach(ctx);
        let autodetect = autodetect_get(ctx);
        if !autodetect.is_null() {
            (*autodetect).NetworkCharacteristicsResult = Some(network_characteristics);
        }
        (PubSub_Subscribe(
            (*ctx).pubSub,
            c"ChannelConnected".as_ptr(),
            clipboard::connected as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
        ) >= 0
            && PubSub_Subscribe(
                (*ctx).pubSub,
                c"ChannelDisconnected".as_ptr(),
                clipboard::disconnected as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
            ) >= 0) as i32
    }
}
unsafe extern "C" fn load_channels(instance: *mut Instance) -> i32 {
    unsafe {
        let ctx = (*instance).context;
        let r = runtime(ctx);
        if (*r).load_channels.is_some_and(|load| load(instance) == 0) {
            return 0;
        }
        (crate::microphone::client::register(ctx, (*r).audio_mask)
            && crate::microphone::client::register(ctx, 128)) as i32
    }
}
unsafe extern "C" fn post_connect(instance: *mut Instance) -> i32 {
    unsafe {
        if gdi_init(instance, PIXEL_FORMAT_BGRX32) == 0 {
            return 0;
        }
        let ctx = (*instance).context;
        crate::interaction::relative_supported(
            freerdp_settings_get_bool((*ctx).settings, FreeRDP_HasRelativeMouseEvent) != 0,
        );
        (*(*ctx).update).BeginPaint = Some(begin_paint);
        (*(*ctx).update).EndPaint = Some(end_paint);
        (*(*ctx).update).DesktopResize = Some(desktop_resize);
        pointer::register(ctx);
        let gdi = &*(*ctx).gdi;
        (*runtime(ctx)).desktop_size = (gdi.width, gdi.height);
        Runtime::event(
            runtime(ctx),
            "desktopSize",
            [("width", gdi.width.into()), ("height", gdi.height.into())],
        );
        1
    }
}
unsafe extern "C" fn post_disconnect(instance: *mut Instance) {
    unsafe {
        let ctx = (*instance).context;
        if let Some(audio) = &(*runtime(ctx)).audio { audio.stop(); }
        PubSub_Unsubscribe(
            (*ctx).pubSub,
            c"ChannelConnected".as_ptr(),
            clipboard::connected as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
        );
        PubSub_Unsubscribe(
            (*ctx).pubSub,
            c"ChannelDisconnected".as_ptr(),
            clipboard::disconnected as unsafe extern "C" fn(*mut c_void, *const ChannelEvent),
        );
        let r = runtime(ctx);
        (*r).audio = None;
        (*r).transport = None;
        (*r).clip = ptr::null_mut();
        (*r).display = ptr::null_mut();
        Runtime::policy(r, "disconnect", []);
        gdi_free(instance);
    }
}
unsafe extern "C" fn begin_paint(ctx: *mut Context) -> i32 {
    unsafe {
        (*(*(*(*ctx).gdi).primary).hdc)
            .hwnd
            .as_mut()
            .unwrap()
            .invalid
            .as_mut()
            .unwrap()
            .null = 1;
        1
    }
}
unsafe extern "C" fn end_paint(ctx: *mut Context) -> i32 {
    unsafe {
        // Empty paint cycles and a newly allocated resize buffer do not prove
        // that the server has sent an image. GDI marks actual drawing invalid.
        let invalid = (*(*(*(*ctx).gdi).primary).hdc)
            .hwnd
            .as_ref()
            .unwrap()
            .invalid
            .as_ref()
            .unwrap();
        if invalid.null == 0 {
            let r = runtime(ctx);
            (*r).paint_pending
                .store(true, std::sync::atomic::Ordering::Release);
            if let Some(ready) = &(*r).paint_ready {
                ready.signal();
            }
            (*r).session.received_image();
        }
        1
    }
}
unsafe extern "C" fn desktop_resize(ctx: *mut Context) -> i32 {
    unsafe {
        let ok = gdi_resize(
            (*ctx).gdi,
            freerdp_settings_get_uint32((*ctx).settings, FreeRDP_DesktopWidth),
            freerdp_settings_get_uint32((*ctx).settings, FreeRDP_DesktopHeight),
        );
        if ok != 0 {
            let r = runtime(ctx);
            let gdi = &*(*ctx).gdi;
            let size = (gdi.width, gdi.height);
            if (*r).desktop_ready && (*r).desktop_size != size && (*r).display.is_null() {
                (*r).session.resolution_changed_without_display_control();
            }
            (*r).desktop_size = size;
            Runtime::event(
                r,
                "desktopSize",
                [("width", gdi.width.into()), ("height", gdi.height.into())],
            );
            Runtime::publish(r);
        }
        ok
    }
}
unsafe extern "C" fn authenticate(
    _: *mut Instance,
    user: *mut *mut c_char,
    password: *mut *mut c_char,
    _: *mut *mut c_char,
    _: i32,
) -> i32 {
    unsafe {
        (!user.is_null() && !(*user).is_null() && !password.is_null() && !(*password).is_null())
            as i32
    }
}
unsafe fn fingerprint(value: *const c_char, flags: u32) -> String {
    unsafe {
        if flags & VERIFY_CERT_FLAG_FP_IS_PEM == 0 {
            return text(value);
        }
        let cert = freerdp_certificate_new_from_pem(value);
        if cert.is_null() {
            return String::new();
        }
        let fp = freerdp_certificate_get_fingerprint(cert);
        let result = text(fp);
        free(fp.cast());
        freerdp_certificate_free(cert);
        result
    }
}
struct CertificateRequest {
    host: *const c_char,
    port: u16,
    subject: *const c_char,
    issuer: *const c_char,
    fp: *const c_char,
    old: *const c_char,
    flags: u32,
    changed: bool,
}
unsafe fn ask(instance: *mut Instance, certificate: CertificateRequest) -> u32 {
    let CertificateRequest {
        host,
        port,
        subject,
        issuer,
        fp,
        old,
        flags,
        changed,
    } = certificate;
    unsafe {
        let r = runtime((*instance).context);
        if let Some(decision) = (*r).session.certificate_automatic_decision() {
            (*r).security.rejected |= decision == 0;
            return decision;
        }
        let host_name = text(host);
        let fingerprint = fingerprint(fp, flags);
        if !(*r).session.stopped() {
            if let Some(decision) = (*r).security.accepted(&host_name, port, &fingerprint) {
                return decision;
            }
        }
        if !(*r).session.certificate_begin() {
            (*r).security.rejected = true;
            return 0;
        }
        Runtime::event(
            r,
            "certificate",
            [
                ("host", format!("{}:{port}", text(host)).into()),
                ("subject", text(subject).into()),
                ("issuer", text(issuer).into()),
                ("fingerprint", fingerprint.clone().into()),
                (
                    "oldFingerprint",
                    if old.is_null() {
                        String::new()
                    } else {
                        self::fingerprint(old, flags)
                    }
                    .into(),
                ),
                ("changed", changed.into()),
            ],
        );
        let decision = (*r).session.certificate_wait() as u32;
        (*r).security
            .record(&host_name, port, &fingerprint, decision);
        decision
    }
}
unsafe extern "C" fn certificate(
    i: *mut Instance,
    h: *const c_char,
    p: u16,
    _: *const c_char,
    s: *const c_char,
    issuer: *const c_char,
    f: *const c_char,
    flags: u32,
) -> u32 {
    unsafe {
        ask(
            i,
            CertificateRequest {
                host: h,
                port: p,
                subject: s,
                issuer,
                fp: f,
                old: ptr::null(),
                flags,
                changed: false,
            },
        )
    }
}
unsafe extern "C" fn changed_certificate(
    i: *mut Instance,
    h: *const c_char,
    p: u16,
    _: *const c_char,
    s: *const c_char,
    issuer: *const c_char,
    f: *const c_char,
    _: *const c_char,
    _: *const c_char,
    old: *const c_char,
    flags: u32,
) -> u32 {
    unsafe {
        ask(
            i,
            CertificateRequest {
                host: h,
                port: p,
                subject: s,
                issuer,
                fp: f,
                old,
                flags,
                changed: true,
            },
        )
    }
}
unsafe extern "C" fn network_characteristics(
    auto: *mut AutoDetect,
    _: i32,
    _: u16,
    result: *const NetworkResult,
) -> i32 {
    unsafe {
        let result = &*result;
        let bandwidth = [
            RDP_NETCHAR_RESULT_TYPE_BW_AVG_RTT,
            RDP_NETCHAR_RESULT_TYPE_BASE_RTT_BW_AVG_RTT,
        ]
        .contains(&result.r#type);
        Runtime::policy(
            runtime((*auto).context),
            "network-report",
            [
                ("latency", (result.averageRTT as i64).into()),
                (
                    "bandwidth",
                    if bandwidth {
                        result.bandwidth as i64
                    } else {
                        -1
                    }
                    .into(),
                ),
            ],
        );
        1
    }
}
