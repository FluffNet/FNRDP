//! Standard ext-data-control clipboard, owned by the RDP peer thread.
use super::*;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    os::unix::net::UnixStream,
    time::Duration,
};
pub type Content = BTreeMap<String, Vec<u8>>;
const LIMIT: u64 = 64 * 1024 * 1024;
static OFFER_REQUESTS: [Message; 2] = [
    message(c"receive", c"sh", ptr::null()),
    message(c"destroy", c"", ptr::null()),
];
static OFFER_EVENT: Message = message(c"offer", c"s", ptr::null());
static OFFER: Interface = Interface {
    name: c"ext_data_control_offer_v1".as_ptr(),
    version: 1,
    methods: 2,
    requests: OFFER_REQUESTS.as_ptr(),
    events: 1,
    signals: &OFFER_EVENT,
};
static SOURCE_REQUESTS: [Message; 2] = [
    message(c"offer", c"s", ptr::null()),
    message(c"destroy", c"", ptr::null()),
];
static SOURCE_EVENTS: [Message; 2] = [
    message(c"send", c"sh", ptr::null()),
    message(c"cancelled", c"", ptr::null()),
];
static SOURCE: Interface = Interface {
    name: c"ext_data_control_source_v1".as_ptr(),
    version: 1,
    methods: 2,
    requests: SOURCE_REQUESTS.as_ptr(),
    events: 2,
    signals: SOURCE_EVENTS.as_ptr(),
};
static SOURCE_TYPES: Types = Types([
    &SOURCE,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static OFFER_TYPES: Types = Types([
    &OFFER,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static DEVICE_REQUESTS: [Message; 3] = [
    message(c"set_selection", c"?o", SOURCE_TYPES.0.as_ptr()),
    message(c"destroy", c"", ptr::null()),
    message(c"set_primary_selection", c"?o", SOURCE_TYPES.0.as_ptr()),
];
static DEVICE_EVENTS: [Message; 4] = [
    message(c"data_offer", c"n", OFFER_TYPES.0.as_ptr()),
    message(c"selection", c"?o", OFFER_TYPES.0.as_ptr()),
    message(c"finished", c"", ptr::null()),
    message(c"primary_selection", c"?o", OFFER_TYPES.0.as_ptr()),
];
static DEVICE: Interface = Interface {
    name: c"ext_data_control_device_v1".as_ptr(),
    version: 1,
    methods: 3,
    requests: DEVICE_REQUESTS.as_ptr(),
    events: 4,
    signals: DEVICE_EVENTS.as_ptr(),
};
unsafe extern "C" {
    static wl_seat_interface: Interface;
}
static DEVICE_TYPES: Types = Types([
    &DEVICE,
    &raw const wl_seat_interface,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static MANAGER_REQUESTS: [Message; 3] = [
    message(c"create_data_source", c"n", SOURCE_TYPES.0.as_ptr()),
    message(c"get_data_device", c"no", DEVICE_TYPES.0.as_ptr()),
    message(c"destroy", c"", ptr::null()),
];
static MANAGER: Interface = Interface {
    name: c"ext_data_control_manager_v1".as_ptr(),
    version: 1,
    methods: 3,
    requests: MANAGER_REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
static REG: Listeners<2> = Listeners([global as *const c_void, removed as *const c_void]);
static SEAT: Listeners<1> = Listeners([seat_caps as *const c_void]);
static DEVICE_LISTENER: Listeners<4> = Listeners([
    offer as *const c_void,
    selection as *const c_void,
    finished as *const c_void,
    primary as *const c_void,
]);
static OFFER_LISTENER: Listeners<1> = Listeners([mime as *const c_void]);
static SOURCE_LISTENER: Listeners<2> =
    Listeners([send as *const c_void, cancelled as *const c_void]);
#[derive(Default)]
struct Offered {
    mimes: Vec<String>,
}
struct Source {
    content: Content,
    cancelled: bool,
}
#[derive(Default)]
struct State {
    manager: *mut c_void,
    seat: *mut c_void,
    selected: *mut c_void,
    offers: BTreeMap<usize, Box<Offered>>,
    changed: bool,
    finished: bool,
}
unsafe extern "C" fn global(
    data: *mut c_void,
    registry: *mut c_void,
    name: u32,
    kind: *const c_char,
    _: u32,
) {
    unsafe {
        let state = &mut *data.cast::<State>();
        let kind = CStr::from_ptr(kind);
        let (interface, target) = if kind == c"ext_data_control_manager_v1" {
            (&MANAGER, &mut state.manager)
        } else if kind == c"wl_seat" && state.seat.is_null() {
            (&wl_seat_interface, &mut state.seat)
        } else {
            return;
        };
        *target = wl_proxy_marshal_flags(
            registry,
            0,
            interface,
            1,
            0,
            name,
            interface.name,
            1u32,
            ptr::null::<c_void>(),
        );
        if kind == c"wl_seat" {
            wl_proxy_add_listener(*target, SEAT.0.as_ptr(), ptr::null_mut());
        }
    }
}
unsafe extern "C" fn seat_caps(_: *mut c_void, _: *mut c_void, _: u32) {}
unsafe extern "C" fn offer(data: *mut c_void, _: *mut c_void, offer: *mut c_void) {
    unsafe {
        let state = &mut *data.cast::<State>();
        if state.offers.len() > 32 {
            state.finished = true;
            return;
        }
        let mut offered = Box::<Offered>::default();
        wl_proxy_add_listener(
            offer,
            OFFER_LISTENER.0.as_ptr(),
            (&mut *offered as *mut Offered).cast(),
        );
        state.offers.insert(offer as usize, offered);
    }
}
unsafe extern "C" fn mime(data: *mut c_void, _: *mut c_void, mime: *const c_char) {
    unsafe {
        let o = &mut *data.cast::<Offered>();
        if o.mimes.len() < 256 {
            let mime = CStr::from_ptr(mime).to_string_lossy();
            if mime.len() < 256 {
                o.mimes.push(mime.into_owned());
            }
        }
    }
}
unsafe extern "C" fn selection(data: *mut c_void, _: *mut c_void, offer: *mut c_void) {
    unsafe {
        let state = &mut *data.cast::<State>();
        state.selected = offer;
        state.changed = true;
    }
}
unsafe extern "C" fn primary(_: *mut c_void, _: *mut c_void, _: *mut c_void) {}
unsafe extern "C" fn finished(data: *mut c_void, _: *mut c_void) {
    unsafe {
        (*data.cast::<State>()).finished = true;
    }
}
unsafe extern "C" fn send(data: *mut c_void, _: *mut c_void, mime: *const c_char, fd: i32) {
    unsafe {
        let source = &*data.cast::<Source>();
        let mime = CStr::from_ptr(mime).to_string_lossy();
        let bytes = source
            .content
            .get(mime.as_ref())
            .cloned()
            .unwrap_or_default();
        // The compositor gives us a pipe, not necessarily a Unix socket.
        let mut file = std::fs::File::from_raw_fd(fd);
        let flags = fcntl(fd, 3);
        if flags >= 0 {
            fcntl(fd, 4, flags | 0x800);
        }
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut offset = 0;
            while offset < bytes.len() && std::time::Instant::now() < deadline {
                match file.write(&bytes[offset..]) {
                    Ok(0) => break,
                    Ok(n) => offset += n,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(_) => break,
                }
            }
        });
    }
}
unsafe extern "C" {
    fn fcntl(fd: i32, command: i32, ...) -> i32;
}
unsafe extern "C" fn cancelled(data: *mut c_void, _: *mut c_void) {
    unsafe {
        (*data.cast::<Source>()).cancelled = true;
    }
}
pub struct Clipboard {
    display: *mut c_void,
    registry: *mut c_void,
    device: *mut c_void,
    state: Box<State>,
    source: Option<(*mut c_void, Box<Source>)>,
}
impl Clipboard {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let socket = CString::new(super::wayland_socket()?).map_err(|e| e.to_string())?;
            let display = wl_display_connect(socket.as_ptr());
            if display.is_null() {
                return Err("Clipboard cannot connect to Wayland".into());
            }
            let mut c = Self {
                display,
                registry: ptr::null_mut(),
                device: ptr::null_mut(),
                state: Box::default(),
                source: None,
            };
            c.registry = wl_proxy_marshal_flags(
                display,
                1,
                &wl_registry_interface,
                1,
                0,
                ptr::null::<c_void>(),
            );
            wl_proxy_add_listener(
                c.registry,
                REG.0.as_ptr(),
                (&mut *c.state as *mut State).cast(),
            );
            wl_display_roundtrip(display);
            if c.state.manager.is_null() || c.state.seat.is_null() {
                return Err("The compositor does not provide clipboard control".into());
            }
            c.device = wl_proxy_marshal_flags(
                c.state.manager,
                1,
                &DEVICE,
                1,
                0,
                ptr::null::<c_void>(),
                c.state.seat,
            );
            wl_proxy_add_listener(
                c.device,
                DEVICE_LISTENER.0.as_ptr(),
                (&mut *c.state as *mut State).cast(),
            );
            wl_display_roundtrip(display);
            Ok(c)
        }
    }
    pub fn poll(&mut self) -> Option<Content> {
        unsafe {
            if wl_display_roundtrip(self.display) < 0 || self.state.finished || !self.state.changed
            {
                return None;
            }
            self.state.changed = false;
            let selected = self.state.selected;
            let mimes = self
                .state
                .offers
                .get(&(selected as usize))
                .map(|o| o.mimes.clone())
                .unwrap_or_default();
            let mut content = Content::new();
            let old = self
                .state
                .offers
                .keys()
                .copied()
                .filter(|p| *p != selected as usize)
                .collect::<Vec<_>>();
            for p in old {
                wl_proxy_marshal_flags(p as *mut c_void, 1, ptr::null(), 1, 1);
                self.state.offers.remove(&p);
            }
            // Skip our own source to avoid synchronous self-reads on the Wayland thread.
            if self
                .source
                .as_ref()
                .is_some_and(|(_, source)| !source.cancelled)
            {
                return None;
            }
            for mime in mimes {
                if !supported(&mime) {
                    continue;
                }
                let Ok((mut reader, writer)) = UnixStream::pair() else {
                    continue;
                };
                let _ = reader.set_read_timeout(Some(Duration::from_secs(2)));
                let c = CString::new(mime.as_str()).ok()?;
                wl_proxy_marshal_flags(
                    selected,
                    0,
                    ptr::null(),
                    1,
                    0,
                    c.as_ptr(),
                    writer.as_raw_fd(),
                );
                wl_display_flush(self.display);
                drop(writer);
                let mut bytes = Vec::new();
                if (&mut reader)
                    .take(LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .is_ok()
                    && bytes.len() as u64 <= LIMIT
                {
                    content.insert(mime, bytes);
                }
            }
            let old = self
                .state
                .offers
                .keys()
                .copied()
                .filter(|p| *p != selected as usize)
                .collect::<Vec<_>>();
            for p in old {
                wl_proxy_marshal_flags(p as *mut c_void, 1, ptr::null(), 1, 1);
                self.state.offers.remove(&p);
            }
            Some(content)
        }
    }
    /// Confirm the exact offered generation before a delayed paste fallback.
    pub fn owns(&mut self, mime: &str, bytes: &[u8]) -> bool {
        if unsafe { wl_display_roundtrip(self.display) } < 0 {
            return false;
        }
        self.source.as_ref().is_some_and(|(_, source)| {
            !source.cancelled && source.content.get(mime).is_some_and(|value| value == bytes)
        })
    }
    pub fn set(&mut self, content: Content) {
        unsafe {
            if content.is_empty() {
                wl_proxy_marshal_flags(self.device, 0, ptr::null(), 1, 0, ptr::null::<c_void>());
                if let Some((old, _)) = self.source.take() {
                    wl_proxy_marshal_flags(old, 1, ptr::null(), 1, 1);
                }
                wl_display_roundtrip(self.display);
                return;
            }
            let source =
                wl_proxy_marshal_flags(self.state.manager, 0, &SOURCE, 1, 0, ptr::null::<c_void>());
            let mut data = Box::new(Source {
                content,
                cancelled: false,
            });
            wl_proxy_add_listener(
                source,
                SOURCE_LISTENER.0.as_ptr(),
                (&mut *data as *mut Source).cast(),
            );
            for mime in data.content.keys() {
                if let Ok(mime) = CString::new(mime.as_str()) {
                    wl_proxy_marshal_flags(source, 0, ptr::null(), 1, 0, mime.as_ptr());
                }
            }
            wl_proxy_marshal_flags(self.device, 0, ptr::null(), 1, 0, source);
            if let Some((old, _)) = self.source.take() {
                wl_proxy_marshal_flags(old, 1, ptr::null(), 1, 1);
            }
            self.source = Some((source, data));
            wl_display_roundtrip(self.display);
        }
    }
}
fn supported(m: &str) -> bool {
    matches!(
        m,
        "text/plain"
            | "text/plain;charset=utf-8"
            | "UTF8_STRING"
            | "text/html"
            | "text/rtf"
            | "application/rtf"
            | "image/png"
            | "image/bmp"
            | "text/uri-list"
    )
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            if let Some((source, _)) = self.source.take() {
                wl_proxy_marshal_flags(source, 1, ptr::null(), 1, 1);
            }
            for p in self.state.offers.keys() {
                wl_proxy_marshal_flags(*p as *mut c_void, 1, ptr::null(), 1, 1);
            }
            if !self.device.is_null() {
                wl_proxy_marshal_flags(self.device, 1, ptr::null(), 1, 1);
            }
            if !self.state.manager.is_null() {
                wl_proxy_marshal_flags(self.state.manager, 2, ptr::null(), 1, 1);
            }
            if !self.state.seat.is_null() {
                wl_proxy_destroy(self.state.seat);
            }
            if !self.registry.is_null() {
                wl_proxy_destroy(self.registry);
            }
            wl_display_flush(self.display);
            wl_display_disconnect(self.display);
        }
    }
}
