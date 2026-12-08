//! Passive, compositor-side pointer-lock observation using public libwayland.
//! No KWin types, private symbols, input interception, rendering or polling.
//! Forward lock state and, on an authenticated reader's explicit request, the
//! current cursor position. Input continues through the compositor's normal
//! Wayland fake-input interface; this adapter never injects input.
use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_int, c_void},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    ptr,
    sync::{Mutex, OnceLock},
};
#[repr(C)]
struct List {
    prev: *mut List,
    next: *mut List,
}
#[repr(C)]
struct Listener {
    link: List,
    notify: unsafe extern "C" fn(*mut Listener, *mut c_void),
}
#[repr(C)]
struct Message {
    name: *const c_char,
    signature: *const c_char,
    types: *const c_void,
}
#[repr(C)]
struct ProtocolMessage {
    resource: *mut c_void,
    opcode: c_int,
    message: *const Message,
    count: c_int,
    arguments: *const c_void,
}
#[repr(C)]
struct Credentials {
    pid: i32,
    uid: u32,
    gid: u32,
}
#[link(name = "wayland-server")]
unsafe extern "C" {
    fn wl_display_get_event_loop(display: *mut c_void) -> *mut c_void;
    fn wl_display_add_protocol_logger(
        display: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, c_int, *const ProtocolMessage),
        data: *mut c_void,
    ) -> *mut c_void;
    fn wl_protocol_logger_destroy(logger: *mut c_void);
    fn wl_resource_get_class(resource: *mut c_void) -> *const c_char;
    fn wl_resource_add_destroy_listener(resource: *mut c_void, listener: *mut Listener);
    fn wl_event_loop_add_fd(
        event_loop: *mut c_void,
        fd: c_int,
        mask: u32,
        callback: unsafe extern "C" fn(c_int, u32, *mut c_void) -> c_int,
        data: *mut c_void,
    ) -> *mut c_void;
    fn wl_event_source_remove(source: *mut c_void) -> c_int;
}
unsafe extern "C" {
    fn geteuid() -> u32;
    fn getsockopt(
        fd: c_int,
        level: c_int,
        option: c_int,
        value: *mut c_void,
        length: *mut u32,
    ) -> c_int;
}
fn peers() -> &'static Mutex<HashMap<usize, usize>> {
    static DISPLAYS: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    DISPLAYS.get_or_init(Mutex::default)
}
unsafe fn unlink(link: *mut List) {
    unsafe {
        (*(*link).prev).next = (*link).next;
        (*(*link).next).prev = (*link).prev;
    }
}
#[repr(C)]
struct Watch {
    listener: Listener,
    owner: *mut Observer,
    resource: usize,
    locked: bool,
}
struct Peer {
    stream: UnixStream,
    source: *mut c_void,
    request: Vec<u8>,
    position_only: bool,
}
struct Observer {
    listener: UnixListener,
    path: PathBuf,
    source: *mut c_void,
    event_loop: *mut c_void,
    logger: *mut c_void,
    locks: HashMap<usize, Box<Watch>>,
    clients: HashMap<c_int, Peer>,
    locked: bool,
    generation: u64,
    seed_locked: bool,
    idle: Option<unsafe extern "C" fn(*mut c_void)>,
    idle_data: *mut c_void,
    position: Option<unsafe extern "C" fn(*mut f64, *mut f64)>,
}
fn position_packet(locked: bool, x: f64, y: f64) -> Option<[u8; 16]> {
    if !x.is_finite()
        || !y.is_finite()
        || (x * 256.0).abs() > i32::MAX as f64
        || (y * 256.0).abs() > i32::MAX as f64
    {
        return None;
    }
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(b"FNPP");
    bytes[4] = 1;
    bytes[5] = u8::from(locked);
    bytes[8..12].copy_from_slice(&((x * 256.0).round() as i32).to_le_bytes());
    bytes[12..].copy_from_slice(&((y * 256.0).round() as i32).to_le_bytes());
    Some(bytes)
}
fn packet(locked: bool, generation: u64) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(b"FNPL");
    bytes[4] = 1;
    bytes[5] = u8::from(locked);
    bytes[8..].copy_from_slice(&generation.to_le_bytes());
    bytes
}
impl Observer {
    fn publish(&mut self) {
        let locked = self.seed_locked || self.locks.values().any(|watch| watch.locked);
        if self.locked == locked {
            return;
        }
        self.locked = locked;
        self.generation = self.generation.wrapping_add(1);
        let bytes = packet(locked, self.generation);
        let stale: Vec<_> = self
            .clients
            .iter_mut()
            .filter_map(|(&fd, peer)| {
                (!peer.position_only && peer.stream.write(&bytes).ok() != Some(bytes.len()))
                    .then_some(fd)
            })
            .collect();
        // Never stall the compositor for a slow/disconnected status reader.
        for fd in stale {
            self.remove_peer(fd);
        }
    }
    fn remove_peer(&mut self, fd: c_int) {
        if let Some(peer) = self.clients.remove(&fd) {
            unsafe {
                wl_event_source_remove(peer.source);
            }
            if self.clients.is_empty()
                && let Some(idle) = self.idle
            {
                unsafe {
                    idle(self.idle_data);
                }
            }
        }
    }
}
unsafe extern "C" fn resource_gone(listener: *mut Listener, _: *mut c_void) {
    unsafe {
        let watch = listener.cast::<Watch>();
        let owner = (*watch).owner;
        let key = (*watch).resource;
        unlink(&mut (*watch).listener.link);
        (*owner).locks.remove(&key);
        (*owner).publish();
    }
}
unsafe extern "C" fn protocol(
    data: *mut c_void,
    direction: c_int,
    message: *const ProtocolMessage,
) {
    // Logger callbacks are synchronous on the compositor's display thread.
    // Do not inspect arguments: they may contain clipboard/input/private data.
    if direction != 1 || message.is_null() {
        return;
    }
    unsafe {
        let message = &*message;
        if message.resource.is_null() || message.message.is_null() {
            return;
        }
        let class = wl_resource_get_class(message.resource);
        if class.is_null() || CStr::from_ptr(class) != c"zwp_locked_pointer_v1" {
            return;
        }
        let name = (*message.message).name;
        if name.is_null() {
            return;
        }
        let active = match CStr::from_ptr(name) {
            name if name == c"locked" => true,
            name if name == c"unlocked" => false,
            _ => return,
        };
        let owner = data.cast::<Observer>();
        let key = message.resource as usize;
        let state = &mut *owner;
        if let Some(watch) = state.locks.get_mut(&key) {
            watch.locked = active;
        } else {
            let mut watch = Box::new(Watch {
                listener: Listener {
                    link: List {
                        prev: ptr::null_mut(),
                        next: ptr::null_mut(),
                    },
                    notify: resource_gone,
                },
                owner,
                resource: key,
                locked: active,
            });
            wl_resource_add_destroy_listener(message.resource, &mut watch.listener);
            state.locks.insert(key, watch);
        }
        state.publish();
    }
}
unsafe extern "C" fn peer_event(fd: c_int, mask: u32, data: *mut c_void) -> c_int {
    unsafe {
        let state = &mut *data.cast::<Observer>();
        if mask & 12 != 0 {
            state.remove_peer(fd);
            return 0;
        }
        let mut failed = false;
        if let Some(peer) = state.clients.get_mut(&fd) {
            // One bounded, read-only position query per event-loop turn.
            let mut bytes = [0u8; 16];
            match peer.stream.read(&mut bytes[..16 - peer.request.len()]) {
                Ok(0) => failed = true,
                Ok(count) => {
                    peer.request.extend_from_slice(&bytes[..count]);
                    if peer.request.len() == 16 {
                        let mut query = [0u8; 16];
                        query[..5].copy_from_slice(b"FNPQ\x01");
                        if peer.request != query {
                            failed = true;
                        } else if let Some(position) = state.position {
                            peer.position_only = true;
                            let (mut x, mut y) = (f64::NAN, f64::NAN);
                            position(&mut x, &mut y);
                            failed = position_packet(state.locked, x, y).is_none_or(|reply| {
                                peer.stream.write(&reply).ok() != Some(reply.len())
                            });
                        } else {
                            failed = true;
                        }
                        peer.request.clear();
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => failed = true,
            }
        }
        if failed {
            state.remove_peer(fd);
        }
    }
    0
}
unsafe extern "C" fn accept(_fd: c_int, _mask: u32, data: *mut c_void) -> c_int {
    unsafe {
        let state = &mut *data.cast::<Observer>();
        for _ in 0..8 {
            let Ok((mut stream, _)) = state.listener.accept() else {
                break;
            };
            if state.clients.len() >= 4 || stream.set_nonblocking(true).is_err() {
                continue;
            }
            let mut credentials = Credentials {
                pid: 0,
                uid: u32::MAX,
                gid: 0,
            };
            let mut size = std::mem::size_of::<Credentials>() as u32;
            if getsockopt(
                stream.as_raw_fd(),
                1,
                17,
                (&mut credentials as *mut Credentials).cast(),
                &mut size,
            ) != 0
                || credentials.uid != geteuid()
            {
                continue;
            }
            let bytes = packet(state.locked, state.generation);
            if stream.write(&bytes).ok() != Some(bytes.len()) {
                continue;
            }
            let fd = stream.as_raw_fd();
            let source = wl_event_loop_add_fd(state.event_loop, fd, 1, peer_event, data);
            if !source.is_null() {
                state.clients.insert(
                    fd,
                    Peer {
                        stream,
                        source,
                        request: Vec::new(),
                        position_only: false,
                    },
                );
            }
        }
    }
    0
}
fn socket_path(name: &Path) -> Option<PathBuf> {
    let path = if name.is_absolute() {
        name.to_path_buf()
    } else {
        PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name)
    };
    let mut value = path.into_os_string();
    value.push(".fnrdp-pointer");
    Some(value.into())
}
unsafe fn attach(display: *mut c_void, name: &Path) {
    if display.is_null() {
        return;
    }
    let Ok(mut displays) = peers().lock() else {
        return;
    };
    if displays.contains_key(&(display as usize)) {
        return;
    }
    let Some(path) = socket_path(name) else {
        return;
    };
    // Remove only a stale socket owned by this compositor user, never a file
    // or symlink and never a live endpoint from another display.
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_socket()
            || meta.uid() != unsafe { geteuid() }
            || UnixStream::connect(&path).is_ok()
        {
            return;
        }
        if std::fs::remove_file(&path).is_err() {
            return;
        }
    }
    let Ok(listener) = UnixListener::bind(&path) else {
        return;
    };
    if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err()
        || listener.set_nonblocking(true).is_err()
    {
        let _ = std::fs::remove_file(path);
        return;
    }
    unsafe {
        let mut state = Box::new(Observer {
            listener,
            path,
            source: ptr::null_mut(),
            event_loop: wl_display_get_event_loop(display),
            logger: ptr::null_mut(),
            locks: HashMap::new(),
            clients: HashMap::new(),
            locked: false,
            generation: 0,
            seed_locked: false,
            idle: None,
            idle_data: ptr::null_mut(),
            position: None,
        });
        let data = (&mut *state as *mut Observer).cast();
        state.source = wl_event_loop_add_fd(
            state.event_loop,
            state.listener.as_raw_fd(),
            1,
            accept,
            data,
        );
        if state.source.is_null() {
            let _ = std::fs::remove_file(&state.path);
            return;
        }
        state.logger = wl_display_add_protocol_logger(display, protocol, data);
        if state.logger.is_null() {
            wl_event_source_remove(state.source);
            let _ = std::fs::remove_file(&state.path);
            return;
        }
        displays.insert(display as usize, Box::into_raw(state) as usize);
    }
}
// These are invoked by the normal, user-loaded QML extension. No preloading,
// process injection, capabilities or replacement compositor executable is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_start(
    display: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    if name.is_null()
        || peers()
            .lock()
            .is_ok_and(|p| p.contains_key(&(display as usize)))
    {
        return ptr::null_mut();
    }
    unsafe {
        use std::os::unix::ffi::OsStrExt;
        attach(
            display,
            Path::new(std::ffi::OsStr::from_bytes(CStr::from_ptr(name).to_bytes())),
        );
    }
    if peers()
        .lock()
        .is_ok_and(|p| p.contains_key(&(display as usize)))
    {
        display
    } else {
        ptr::null_mut()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_seed(display: *mut c_void, locked: bool) {
    let pointer = peers()
        .lock()
        .ok()
        .and_then(|p| p.get(&(display as usize)).copied());
    if let Some(pointer) = pointer {
        unsafe {
            let state = &mut *(pointer as *mut Observer);
            state.seed_locked = locked;
            state.publish();
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_position_callback(
    display: *mut c_void,
    callback: unsafe extern "C" fn(*mut f64, *mut f64),
) {
    let pointer = peers()
        .lock()
        .ok()
        .and_then(|p| p.get(&(display as usize)).copied());
    if let Some(pointer) = pointer {
        unsafe {
            (*(pointer as *mut Observer)).position = Some(callback);
        }
    }
}
// Resolve only out-of-line Qt/KWin accessors. The adapter never embeds KWin
// class layouts, member offsets or an exact compositor-version requirement.
const INTERFACES: [&CStr; 7] = [
    c"_ZN4KWin13WaylandServer6s_selfE",
    c"_ZNK4KWin7DisplaycvP10wl_displayEv",
    c"_ZNK4KWin7Display11socketNamesEv",
    c"_ZNK4KWin13SeatInterface21focusedPointerSurfaceEv",
    c"_ZNK4KWin16SurfaceInterface13lockedPointerEv",
    c"_ZNK4KWin24LockedPointerV1Interface8isLockedEv",
    c"_ZN4KWin6Effect9cursorPosEv",
];
fn resolve_interfaces(
    mut resolve: impl FnMut(&CStr) -> *mut c_void,
) -> Result<[usize; 7], &'static CStr> {
    let mut interfaces = [0; 7];
    for (index, name) in INTERFACES.iter().enumerate() {
        let address = resolve(name);
        if address.is_null() {
            return Err(name);
        }
        interfaces[index] = address as usize;
    }
    Ok(interfaces)
}
#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
#[unsafe(no_mangle)]
pub extern "C" fn fnrdp_pointer_interface(index: u32) -> *mut c_void {
    static API: OnceLock<Option<[usize; 7]>> = OnceLock::new();
    let interfaces = API.get_or_init(|| {
        match resolve_interfaces(|name| unsafe { dlsym(ptr::null_mut(), name.as_ptr()) }) {
            Ok(interfaces) => Some(interfaces),
            Err(name) => {
                eprintln!(
                    "FNRDP mouse locking unavailable: compositor interface {} is missing",
                    name.to_string_lossy()
                );
                None
            }
        }
    });
    interfaces
        .as_ref()
        .and_then(|api| api.get(index as usize))
        .copied()
        .unwrap_or_default() as *mut c_void
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_idle_callback(
    display: *mut c_void,
    callback: unsafe extern "C" fn(*mut c_void),
    data: *mut c_void,
) {
    let pointer = peers()
        .lock()
        .ok()
        .and_then(|p| p.get(&(display as usize)).copied());
    if let Some(pointer) = pointer {
        unsafe {
            let state = &mut *(pointer as *mut Observer);
            state.idle = Some(callback);
            state.idle_data = data;
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_has_peers(display: *mut c_void) -> bool {
    let pointer = peers()
        .lock()
        .ok()
        .and_then(|p| p.get(&(display as usize)).copied());
    pointer.is_some_and(|pointer| unsafe { !(*(pointer as *mut Observer)).clients.is_empty() })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnrdp_pointer_stop(display: *mut c_void) {
    unsafe {
        let state = peers()
            .lock()
            .ok()
            .and_then(|mut p| p.remove(&(display as usize)));
        if let Some(state) = state {
            let mut state = Box::from_raw(state as *mut Observer);
            wl_protocol_logger_destroy(state.logger);
            for watch in state.locks.values_mut() {
                unlink(&mut watch.listener.link);
            }
            for peer in state.clients.values() {
                wl_event_source_remove(peer.source);
            }
            wl_event_source_remove(state.source);
            let _ = std::fs::remove_file(&state.path);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn position_reply_rejects_invalid_values_and_preserves_fixed_precision() {
        let bytes = position_packet(true, -100.25, 1.5).unwrap();
        assert_eq!(&bytes[..8], b"FNPP\x01\x01\0\0");
        assert_eq!(i32::from_le_bytes(bytes[8..12].try_into().unwrap()), -25664);
        assert_eq!(i32::from_le_bytes(bytes[12..].try_into().unwrap()), 384);
        assert!(position_packet(false, f64::NAN, 0.0).is_none());
        assert!(position_packet(false, 0.0, f64::INFINITY).is_none());
        assert!(position_packet(false, 10000000.0, 0.0).is_none());
    }
    #[repr(C)]
    struct Interface {
        name: *const c_char,
        version: i32,
        requests: i32,
        methods: *const Message,
        events: i32,
        event_types: *const Message,
    }
    unsafe extern "C" {
        fn wl_display_create() -> *mut c_void;
        fn wl_display_add_socket(display: *mut c_void, name: *const c_char) -> i32;
        fn wl_display_destroy(display: *mut c_void);
        fn wl_client_create(display: *mut c_void, fd: i32) -> *mut c_void;
        fn wl_resource_create(
            client: *mut c_void,
            interface: *const Interface,
            version: i32,
            id: u32,
        ) -> *mut c_void;
        fn wl_resource_post_event(resource: *mut c_void, opcode: u32, ...);
        fn wl_resource_destroy(resource: *mut c_void);
        fn wl_event_loop_dispatch(event_loop: *mut c_void, timeout: i32) -> i32;
    }
    fn read_state(stream: &mut UnixStream) -> (bool, u64) {
        let mut bytes = [0u8; 16];
        stream.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes[..4], b"FNPL");
        assert_eq!(bytes[4], 1);
        (
            bytes[5] != 0,
            u64::from_le_bytes(bytes[8..].try_into().unwrap()),
        )
    }
    #[test]
    fn real_wayland_logger_tracks_lock_destroy_and_display_cleanup() {
        use std::os::fd::IntoRawFd;
        let name = format!("/tmp/fnrdp-pointer-observer-test-{}", std::process::id());
        let endpoint = socket_path(Path::new(&name)).unwrap();
        let name = std::ffi::CString::new(name).unwrap();
        unsafe {
            let display = wl_display_create();
            assert!(!display.is_null());
            assert_eq!(wl_display_add_socket(display, name.as_ptr()), 0);
            assert_eq!(fnrdp_pointer_start(display, name.as_ptr()), display);
            assert!(fnrdp_pointer_start(display, name.as_ptr()).is_null());
            let mut idle_count = 0u32;
            unsafe extern "C" fn idle(data: *mut c_void) {
                unsafe {
                    *data.cast::<u32>() += 1;
                }
            }
            fnrdp_pointer_idle_callback(display, idle, (&mut idle_count as *mut u32).cast());
            let mut reader = UnixStream::connect(&endpoint).unwrap();
            reader
                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(read_state(&mut reader), (false, 0));
            unsafe extern "C" fn position(x: *mut f64, y: *mut f64) {
                unsafe {
                    *x = -10.25;
                    *y = 40.5;
                }
            }
            fnrdp_pointer_position_callback(display, position);
            let mut position_reader = UnixStream::connect(&endpoint).unwrap();
            position_reader
                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(read_state(&mut position_reader), (false, 0));
            let mut query = [0; 16];
            query[..5].copy_from_slice(b"FNPQ\x01");
            position_reader.write_all(&query[..7]).unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            position_reader.write_all(&query[7..]).unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            let mut response = [0; 16];
            position_reader.read_exact(&mut response).unwrap();
            assert_eq!(response, position_packet(false, -10.25, 40.5).unwrap());
            let (server, _client) = UnixStream::pair().unwrap();
            let client = wl_client_create(display, server.into_raw_fd());
            assert!(!client.is_null());
            let events = [
                Message {
                    name: c"locked".as_ptr(),
                    signature: c"".as_ptr(),
                    types: ptr::null(),
                },
                Message {
                    name: c"unlocked".as_ptr(),
                    signature: c"".as_ptr(),
                    types: ptr::null(),
                },
            ];
            let interface = Interface {
                name: c"zwp_locked_pointer_v1".as_ptr(),
                version: 1,
                requests: 0,
                methods: ptr::null(),
                events: 2,
                event_types: events.as_ptr(),
            };
            let resource = wl_resource_create(client, &interface, 1, 0);
            assert!(!resource.is_null());
            wl_resource_post_event(resource, 0u32);
            assert_eq!(read_state(&mut reader), (true, 1));
            position_reader.write_all(&query).unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            position_reader.read_exact(&mut response).unwrap();
            assert_eq!(response, position_packet(true, -10.25, 40.5).unwrap());
            drop(position_reader);
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            wl_resource_post_event(resource, 1u32);
            assert_eq!(read_state(&mut reader), (false, 2));
            wl_resource_post_event(resource, 0u32);
            assert_eq!(read_state(&mut reader), (true, 3));
            // A crashed application's resource can disappear without unlock.
            wl_resource_destroy(resource);
            assert_eq!(read_state(&mut reader), (false, 4));
            let mut second = UnixStream::connect(&endpoint).unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(read_state(&mut second), (false, 4));
            drop(second);
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(idle_count, 0);
            assert!(fnrdp_pointer_has_peers(display));
            drop(reader);
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(idle_count, 1);
            assert!(!fnrdp_pointer_has_peers(display));
            let mut reader = UnixStream::connect(&endpoint).unwrap();
            wl_event_loop_dispatch(wl_display_get_event_loop(display), 0);
            assert_eq!(read_state(&mut reader), (false, 4));
            fnrdp_pointer_stop(display);
            wl_display_destroy(display);
            assert!(!endpoint.exists());
            assert_eq!(reader.read(&mut [0u8; 1]).unwrap(), 0);
        }
    }
    #[test]
    fn compositor_compatibility_depends_on_accessors_not_version_numbers() {
        let api = resolve_interfaces(|_| std::ptr::dangling_mut::<c_void>()).unwrap();
        assert!(api.iter().all(|address| *address != 0));
        for missing in INTERFACES {
            assert_eq!(
                resolve_interfaces(|name| {
                    if name == missing {
                        ptr::null_mut()
                    } else {
                        std::ptr::dangling_mut::<c_void>()
                    }
                }),
                Err(missing)
            );
        }
    }
    #[test]
    fn status_is_small_versioned_and_contains_no_protocol_arguments() {
        let p = packet(true, 123);
        assert_eq!(&p[..8], b"FNPL\x01\x01\0\0");
        assert_eq!(u64::from_le_bytes(p[8..].try_into().unwrap()), 123);
    }
}
