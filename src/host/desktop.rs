//! Native KWin capture/input. All Wayland objects stay on the peer thread.
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ptr,
};
#[path = "desktop/clipboard.rs"]
pub mod clipboard;
#[path = "desktop/outputs.rs"]
pub mod outputs;
mod text;
pub mod dmabuf;
pub mod feed;
pub(super) fn capture_modifier()->u64 {
    std::env::var("FNRDP_HOST_CAPTURE_MODIFIER").ok().and_then(|v|u64::from_str_radix(v.strip_prefix("0x").unwrap_or(&v),16).ok()).unwrap_or(0)
}
#[repr(C)]
struct Message {
    name: *const c_char,
    signature: *const c_char,
    types: *const *const Interface,
}
#[repr(C)]
struct Interface {
    name: *const c_char,
    version: i32,
    methods: i32,
    requests: *const Message,
    events: i32,
    signals: *const Message,
}
unsafe impl Sync for Message {}
unsafe impl Sync for Interface {}
struct Types([*const Interface; 8]);
unsafe impl Sync for Types {}
struct Listeners<const N: usize>([*const c_void; N]);
unsafe impl<const N: usize> Sync for Listeners<N> {}
const fn message(
    name: &'static CStr,
    sig: &'static CStr,
    types: *const *const Interface,
) -> Message {
    Message {
        name: name.as_ptr(),
        signature: sig.as_ptr(),
        types,
    }
}
// Version 1 is sufficient for querying lock keys on stock KWin.
static KEY_STATE_REQUEST: Message = message(c"fetchStates", c"", ptr::null());
static KEY_STATE_EVENT: Message = message(c"stateChanged", c"uu", ptr::null());
static KEY_STATE: Interface = Interface {
    name: c"org_kde_kwin_keystate".as_ptr(),
    version: 1,
    methods: 1,
    requests: &KEY_STATE_REQUEST,
    events: 1,
    signals: &KEY_STATE_EVENT,
};
unsafe extern "C" fn key_state_changed(data: *mut c_void, _: *mut c_void, key: u32, state: u32) {
    if let Some(lock) = unsafe { (*data.cast::<Globals>()).locks.get_mut(key as usize) } {
        *lock = Some(state == 2);
    }
}
static KEY_STATE_LISTENER: Listeners<1> = Listeners([key_state_changed as *const c_void]);
static STREAM_EVENTS: [Message; 3] = [
    message(c"closed", c"", ptr::null()),
    message(c"created", c"u", ptr::null()),
    message(c"failed", c"s", ptr::null()),
];
static STREAM_REQUEST: Message = message(c"close", c"", ptr::null());
static STREAM: Interface = Interface {
    name: c"zkde_screencast_stream_unstable_v1".as_ptr(),
    version: 4,
    methods: 1,
    requests: &STREAM_REQUEST,
    events: 3,
    signals: STREAM_EVENTS.as_ptr(),
};
static STREAM_TYPES: Types = Types([
    &STREAM,
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
    ptr::null(),
]);
static CAST_REQUESTS: [Message; 6] = [
    message(c"stream_output", c"nou", STREAM_TYPES.0.as_ptr()),
    message(c"stream_window", c"nsu", STREAM_TYPES.0.as_ptr()),
    message(c"destroy", c"", ptr::null()),
    message(
        c"stream_virtual_output",
        c"2nsiifu",
        STREAM_TYPES.0.as_ptr(),
    ),
    message(c"stream_region", c"3niiuufu", STREAM_TYPES.0.as_ptr()),
    message(
        c"stream_virtual_output_with_description",
        c"4nssiifu",
        STREAM_TYPES.0.as_ptr(),
    ),
];
static CAST: Interface = Interface {
    name: c"zkde_screencast_unstable_v1".as_ptr(),
    version: 4,
    methods: 6,
    requests: CAST_REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
static INPUT_REQUESTS: [Message; 13] = [
    message(c"authenticate", c"ss", ptr::null()),
    message(c"pointer_motion", c"ff", ptr::null()),
    message(c"button", c"uu", ptr::null()),
    message(c"axis", c"uf", ptr::null()),
    message(c"touch_down", c"2uff", ptr::null()),
    message(c"touch_motion", c"2uff", ptr::null()),
    message(c"touch_up", c"2u", ptr::null()),
    message(c"touch_cancel", c"2", ptr::null()),
    message(c"touch_frame", c"2", ptr::null()),
    message(c"pointer_motion_absolute", c"3ff", ptr::null()),
    message(c"keyboard_key", c"4uu", ptr::null()),
    message(c"destroy", c"5", ptr::null()),
    message(c"keyboard_keysym", c"6uu", ptr::null()),
];
static INPUT: Interface = Interface {
    name: c"org_kde_kwin_fake_input".as_ptr(),
    version: 6,
    methods: 13,
    requests: INPUT_REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
static REG_LISTENER: Listeners<2> = Listeners([global as *const c_void, removed as *const c_void]);
static STREAM_LISTENER: Listeners<3> = Listeners([
    closed as *const c_void,
    created as *const c_void,
    failed as *const c_void,
]);
#[link(name = "wayland-client")]
unsafe extern "C" {
    static wl_registry_interface: Interface;
    static wl_output_interface: Interface;
    fn wl_display_connect(name: *const c_char) -> *mut c_void;
    fn wl_display_disconnect(display: *mut c_void);
    fn wl_display_roundtrip(display: *mut c_void) -> i32;
    fn wl_display_flush(display: *mut c_void) -> i32;
    fn wl_proxy_marshal_flags(
        proxy: *mut c_void,
        opcode: u32,
        interface: *const Interface,
        version: u32,
        flags: u32,
        ...
    ) -> *mut c_void;
    fn wl_proxy_add_listener(
        proxy: *mut c_void,
        listener: *const *const c_void,
        data: *mut c_void,
    ) -> i32;
    fn wl_proxy_destroy(proxy: *mut c_void);
}
#[derive(Default)]
#[allow(clippy::vec_box)] // Callback data must keep a stable address.
struct Globals {
    cast: *mut c_void,
    input: *mut c_void,
    input_version: u32,
    key_state: *mut c_void,
    locks: [Option<bool>; 2],
    outputs: Vec<Box<OutputIdentity>>,
}
#[derive(Default)]
struct OutputIdentity {
    proxy: *mut c_void,
    name: String,
}
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn output_geometry(
    _: *mut c_void,
    _: *mut c_void,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: *const c_char,
    _: *const c_char,
    _: i32,
) {
}
unsafe extern "C" fn output_mode(_: *mut c_void, _: *mut c_void, _: u32, _: i32, _: i32, _: i32) {}
unsafe extern "C" fn output_done(_: *mut c_void, _: *mut c_void) {}
unsafe extern "C" fn output_scale(_: *mut c_void, _: *mut c_void, _: i32) {}
unsafe extern "C" fn output_name(data: *mut c_void, _: *mut c_void, name: *const c_char) {
    unsafe {
        (*data.cast::<OutputIdentity>()).name = CStr::from_ptr(name).to_string_lossy().into_owned();
    }
}
unsafe extern "C" fn output_description(_: *mut c_void, _: *mut c_void, _: *const c_char) {}
static OUTPUT_LISTENER: Listeners<6> = Listeners([
    output_geometry as *const c_void,
    output_mode as *const c_void,
    output_done as *const c_void,
    output_scale as *const c_void,
    output_name as *const c_void,
    output_description as *const c_void,
]);
unsafe extern "C" fn global(
    data: *mut c_void,
    registry: *mut c_void,
    name: u32,
    kind: *const c_char,
    version: u32,
) {
    unsafe {
        let g = &mut *data.cast::<Globals>();
        let kind = CStr::from_ptr(kind);
        if kind == c"wl_output" && version >= 4 {
            let proxy = wl_proxy_marshal_flags(
                registry,
                0,
                &wl_output_interface,
                4,
                0,
                name,
                wl_output_interface.name,
                4u32,
                ptr::null::<c_void>(),
            );
            let mut output = Box::new(OutputIdentity {
                proxy,
                ..Default::default()
            });
            wl_proxy_add_listener(
                proxy,
                OUTPUT_LISTENER.0.as_ptr(),
                (&mut *output as *mut OutputIdentity).cast(),
            );
            g.outputs.push(output);
            return;
        }
        let (interface, target) = if kind == c"zkde_screencast_unstable_v1" {
            (&CAST, &mut g.cast)
        } else if kind == c"org_kde_kwin_fake_input" {
            g.input_version = version.min(6);
            (&INPUT, &mut g.input)
        } else if kind == c"org_kde_kwin_keystate" {
            (&KEY_STATE, &mut g.key_state)
        } else {
            return;
        };
        *target = wl_proxy_marshal_flags(
            registry,
            0,
            interface,
            version.min(interface.version as u32),
            0,
            name,
            interface.name,
            version.min(interface.version as u32),
            ptr::null::<c_void>(),
        );
    }
}
unsafe extern "C" fn removed(_: *mut c_void, _: *mut c_void, _: u32) {}
#[derive(Default)]
struct StreamState {
    node: u32,
    error: Option<String>,
}
unsafe extern "C" fn closed(data: *mut c_void, _: *mut c_void) {
    unsafe {
        (*data.cast::<StreamState>()).error = Some("KWin closed the desktop stream".into());
    }
}
unsafe extern "C" fn created(data: *mut c_void, _: *mut c_void, node: u32) {
    unsafe {
        (*data.cast::<StreamState>()).node = node;
    }
}
unsafe extern "C" fn failed(data: *mut c_void, _: *mut c_void, error: *const c_char) {
    unsafe {
        (*data.cast::<StreamState>()).error =
            Some(CStr::from_ptr(error).to_string_lossy().into_owned());
    }
}
pub struct Desktop {
    display: *mut c_void,
    registry: *mut c_void,
    globals: Box<Globals>,
    streams: Vec<(*mut c_void, Box<StreamState>, bool)>,
    pub origin: (i32, i32),
    pub pointer_regions: Vec<super::input::PointerRegion>,
    keys: std::collections::BTreeSet<u32>,
    buttons: std::cell::RefCell<std::collections::BTreeSet<u32>>,
    unicode: super::input::Unicode,
    text_input: Option<text::TextInput>,
    text_unavailable: bool,
    position: std::cell::RefCell<super::pointer_observer::Position>,
}
pub fn wayland_socket() -> Result<String, String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let runtime = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "Missing desktop runtime")?;
    let owner = std::fs::metadata(&runtime)
        .map_err(|e| e.to_string())?
        .uid();
    let valid = |name: &str| {
        !name.is_empty()
            && std::path::Path::new(name).components().count() == 1
            && std::fs::metadata(std::path::Path::new(&runtime).join(name))
                .is_ok_and(|m| m.file_type().is_socket() && m.uid() == owner)
    };
    if let Ok(out) = std::process::Command::new("/usr/bin/systemctl")
        .args(["--user", "show-environment"])
        .output()
    {
        if out.status.success() && out.stdout.len() < 131072 {
            if let Some(name) = String::from_utf8_lossy(&out.stdout)
                .lines()
                .find_map(|line| line.strip_prefix("WAYLAND_DISPLAY="))
                .filter(|name| valid(name))
            {
                return Ok(name.to_owned());
            }
        }
    }
    if let Ok(name) = std::env::var("WAYLAND_DISPLAY") {
        if valid(&name) {
            return Ok(name);
        }
    }
    let mut sockets = std::fs::read_dir(&runtime)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("wayland-") && valid(name))
        .collect::<Vec<_>>();
    sockets.sort();
    sockets
        .into_iter()
        .next()
        .ok_or_else(|| "No active Wayland desktop. Log in locally first.".into())
}
impl Desktop {
    pub fn connect() -> Result<Self, String> {
        unsafe {
            let socket = CString::new(wayland_socket()?).map_err(|_| "Invalid desktop socket")?;
            let display = wl_display_connect(socket.as_ptr());
            if display.is_null() {
                return Err("No active Wayland desktop. Log in locally first.".into());
            }
            let mut desktop = Self {
                display,
                registry: ptr::null_mut(),
                globals: Box::default(),
                streams: Vec::new(),
                origin: (0, 0),
                pointer_regions: Vec::new(),
                keys: Default::default(),
                buttons: Default::default(),
                unicode: Default::default(),
                text_input: None,
                text_unavailable: false,
                position: std::cell::RefCell::new(super::pointer_observer::Position::new(socket.to_str().unwrap())),
            };
            desktop.registry = wl_proxy_marshal_flags(
                display,
                1,
                &wl_registry_interface,
                1,
                0,
                ptr::null::<c_void>(),
            );
            wl_proxy_add_listener(
                desktop.registry,
                REG_LISTENER.0.as_ptr(),
                (&mut *desktop.globals as *mut Globals).cast(),
            );
            if wl_display_roundtrip(display) < 0
                || desktop.globals.cast.is_null()
                || desktop.globals.input.is_null()
            {
                return Err("KWin capture/input access unavailable. Install the FNRDP Host desktop entry and start its system service.".into());
            }
            if !desktop.globals.key_state.is_null() {
                wl_proxy_add_listener(
                    desktop.globals.key_state,
                    KEY_STATE_LISTENER.0.as_ptr(),
                    (&mut *desktop.globals as *mut Globals).cast(),
                );
            }
            wl_proxy_marshal_flags(
                desktop.globals.input,
                0,
                ptr::null(),
                desktop.globals.input_version,
                0,
                c"FNRDP Host".as_ptr(),
                c"Authenticated remote desktop".as_ptr(),
            );
            Ok(desktop)
        }
    }
    pub fn stream(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        virtual_name: Option<&str>,
    ) -> Result<u32, String> {
        unsafe {
            let stream = if let Some(name) = virtual_name {
                let name = CString::new(name).map_err(|_| "Invalid display name")?;
                wl_proxy_marshal_flags(
                    self.globals.cast,
                    3,
                    &STREAM,
                    4,
                    0,
                    ptr::null::<c_void>(),
                    name.as_ptr(),
                    w as i32,
                    h as i32,
                    256i32,
                    4u32, // Separate pointer metadata; never embed a second cursor in video.
                )
            } else {
                wl_proxy_marshal_flags(
                    self.globals.cast,
                    4,
                    &STREAM,
                    4,
                    0,
                    ptr::null::<c_void>(),
                    x,
                    y,
                    w,
                    h,
                    256i32,
                    4u32,
                )
            };
            self.finish_stream(stream, virtual_name.is_some())
        }
    }
    pub fn capture_output(&mut self, name: &str) -> Result<u32, String> {
        unsafe {
            wl_display_roundtrip(self.display);
            let output = self
                .globals
                .outputs
                .iter()
                .find(|o| o.name == name)
                .ok_or("Capture output is unavailable")?;
            let stream = wl_proxy_marshal_flags(
                self.globals.cast,
                0,
                &STREAM,
                4,
                0,
                ptr::null::<c_void>(),
                output.proxy,
                4u32,
            );
            self.finish_stream(stream, false)
        }
    }
    fn finish_stream(&mut self, stream: *mut c_void, virtual_output: bool) -> Result<u32, String> {
        unsafe {
            if stream.is_null() {
                return Err("Cannot request desktop stream".into());
            }
            let mut state = Box::<StreamState>::default();
            wl_proxy_add_listener(
                stream,
                STREAM_LISTENER.0.as_ptr(),
                (&mut *state as *mut StreamState).cast(),
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while state.node == 0 && state.error.is_none() && std::time::Instant::now() < deadline {
                if wl_display_roundtrip(self.display) < 0 {
                    return Err("KWin stream request failed".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if let Some(e) = state.error.take() {
                // KWin can register a virtual connector initially disabled. Keep its
                // owner alive, let KScreen enable it, then capture its workspace region.
                if virtual_output && e == "Could not find output" {
                    self.streams.push((stream, state, virtual_output));
                    return Ok(0);
                }
                return Err(e);
            }
            let node = state.node;
            self.streams.push((stream, state, virtual_output));
            if node == 0 {
                return Err("KWin did not supply a PipeWire stream".into());
            }
            Ok(node)
        }
    }
    pub fn retire_capture_streams(&mut self, nodes: &[u32]) {
        self.streams.retain(|(stream, state, owner)| {
            if *owner || nodes.contains(&state.node) {
                true
            } else {
                unsafe {
                    wl_proxy_marshal_flags(*stream, 0, ptr::null(), 4, 1);
                }
                false
            }
        });
    }
    pub fn extended_mouse(&self, flags: u16, x: u16, y: u16) {
        self.mouse(0x800, x, y);
        for (flag, button) in [(1, 0x113u32), (2, 0x114)] {
            if flags & flag != 0 {
                if flags & 0x8000 != 0 {
                    self.buttons.borrow_mut().insert(button);
                } else {
                    self.buttons.borrow_mut().remove(&button);
                }
                unsafe {
                    wl_proxy_marshal_flags(
                        self.globals.input,
                        2,
                        ptr::null(),
                        self.globals.input_version,
                        0,
                        button,
                        u32::from(flags & 0x8000 != 0),
                    );
                }
            }
        }
        unsafe {
            wl_display_flush(self.display);
        }
    }
    pub fn mouse(&self, flags: u16, x: u16, y: u16) {
        self.mouse_impl(flags, Some((x, y)));
    }
    pub fn relative_mouse(&self, flags: u16, x: i16, y: i16) {
        unsafe {
            if x != 0 || y != 0 {
                wl_proxy_marshal_flags(
                    self.globals.input,
                    1,
                    ptr::null(),
                    self.globals.input_version,
                    0,
                    i32::from(x) * 256,
                    i32::from(y) * 256,
                );
            }
        }
        self.mouse_impl(flags, None);
    }
    fn mouse_impl(&self, flags: u16, position: Option<(u16, u16)>) {
        unsafe {
            // Button PDUs carry their own position too. A client need not send
            // a separate move first, especially after reconnecting its input.
            if flags & 0x7800 != 0
                && let Some((x, y)) = position
            {
                let position = super::input::pointer_position(&self.pointer_regions, x, y)
                    .unwrap_or((
                        (i32::from(x) + self.origin.0) * 256,
                        (i32::from(y) + self.origin.1) * 256,
                    ));
                // Preserve one relative source for both desktop and captured
                // input. Older SDL/Xwayland consumers cache the first source's
                // axis mode and corrupt counts after absolute/relative changes.
                // Finish earlier fake-input requests before reading the real
                // cursor, so queued movement and application warps cannot make
                // this delta drift. The query is local and bounded.
                let relative = if wl_display_roundtrip(self.display) >= 0 {
                    self.position.borrow_mut().get()
                } else { None };
                let motion = super::input::absolute_motion(position, relative);
                if let Some((opcode, x, y)) = motion { wl_proxy_marshal_flags(
                    self.globals.input,
                    opcode,
                    ptr::null(),
                    self.globals.input_version,
                    0,
                    x,
                    y,
                ); }
            }
            for (flag, button) in [(0x1000, 0x110u32), (0x2000, 0x111), (0x4000, 0x112)] {
                if flags & flag != 0 {
                    if flags & 0x8000 != 0 {
                        self.buttons.borrow_mut().insert(button);
                    } else {
                        self.buttons.borrow_mut().remove(&button);
                    }
                    wl_proxy_marshal_flags(
                        self.globals.input,
                        2,
                        ptr::null(),
                        self.globals.input_version,
                        0,
                        button,
                        u32::from(flags & 0x8000 != 0),
                    );
                }
            }
            if flags & 0x600 != 0 {
                let delta = if flags & 0x100 != 0 {
                    (flags & 0x1ff) as i32 - 512
                } else {
                    (flags & 0x1ff) as i32
                };
                wl_proxy_marshal_flags(
                    self.globals.input,
                    3,
                    ptr::null(),
                    self.globals.input_version,
                    0,
                    u32::from(flags & 0x400 != 0),
                    -delta * 256 / 8,
                );
            }
            wl_display_flush(self.display);
        }
    }
    pub fn synchronize_lock_keys(&mut self, flags: u32) {
        let proxy = self.globals.key_state;
        if proxy.is_null() {
            return;
        }
        unsafe {
            self.globals.locks = [None; 2];
            wl_proxy_marshal_flags(proxy, 0, ptr::null(), 1, 0);
            if wl_display_roundtrip(self.display) < 0 {
                return;
            }
        }
        for (actual, (mask, key)) in self.globals.locks.into_iter().zip([(4, 58), (2, 69)]) {
            if actual.is_some_and(|locked| locked != (flags & mask != 0)) {
                self.key(key, true);
                self.key(key, false);
            }
        }
    }
    pub fn key(&mut self, key: u32, down: bool) {
        unsafe {
            if down {
                self.keys.insert(key);
            } else {
                self.keys.remove(&key);
            }
            wl_proxy_marshal_flags(
                self.globals.input,
                10,
                ptr::null(),
                self.globals.input_version,
                0,
                key,
                u32::from(down),
            );
            wl_display_flush(self.display);
        }
    }
    pub fn unicode(&mut self, unit: u16, down: bool) {
        // Committed text is independent of the physical keyboard's layout and
        // modifiers. UTF-16 release events must not commit a second character.
        let Some(character) = self.unicode.text(unit, down) else { return; };
        let code = character as u32;
        if self.text_input.is_none() && !self.text_unavailable {
            match text::TextInput::connect() {
                Ok(input) => { self.text_input = Some(input); eprintln!("Unicode text input ready (KWin EIS)"); }
                Err(reason) => { self.text_unavailable = true; eprintln!("Unicode text input unavailable: {reason}"); }
            }
        }
        if self.text_input.as_mut().is_some_and(|input| !input.send(code)) {
            self.text_input.take();
            self.text_unavailable = true;
            eprintln!("Unicode text input lost; reconnect to restore text input");
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            for button in self.buttons.borrow_mut().iter() {
                wl_proxy_marshal_flags(
                    self.globals.input,
                    2,
                    ptr::null(),
                    self.globals.input_version,
                    0,
                    *button,
                    0u32,
                );
            }
            for key in self.keys.clone() {
                self.key(key, false);
            }
            for (stream, _, _) in &self.streams {
                wl_proxy_marshal_flags(*stream, 0, ptr::null(), 4, 1);
            }
            if !self.globals.cast.is_null() {
                wl_proxy_marshal_flags(self.globals.cast, 2, ptr::null(), 4, 1);
            }
            if !self.globals.input.is_null() {
                if self.globals.input_version >= 5 {
                    wl_proxy_marshal_flags(
                        self.globals.input,
                        11,
                        ptr::null(),
                        self.globals.input_version,
                        1,
                    );
                } else {
                    wl_proxy_destroy(self.globals.input);
                }
            }
            if !self.globals.key_state.is_null() {
                wl_proxy_destroy(self.globals.key_state);
            }
            if !self.registry.is_null() {
                wl_proxy_destroy(self.registry);
            }
            wl_display_flush(self.display);
            wl_display_disconnect(self.display);
        }
    }
}

#[link(name = "gstreamer-1.0")]
unsafe extern "C" {
    fn gst_init(argc: *mut i32, argv: *mut *mut *mut c_char);
    fn gst_element_factory_find(name: *const c_char) -> *mut c_void;
    fn gst_parse_launch(desc: *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn gst_element_set_state(element: *mut c_void, state: i32) -> i32;
    fn gst_bin_get_by_name(bin: *mut c_void, name: *const c_char) -> *mut c_void;
    pub(super) fn gst_sample_get_buffer(sample: *mut c_void) -> *mut c_void;
    fn gst_buffer_get_flags(buffer: *mut c_void) -> u32;
    fn gst_sample_get_caps(sample: *mut c_void) -> *mut c_void;
    fn gst_caps_get_structure(caps: *mut c_void, index: u32) -> *mut c_void;
    fn gst_structure_get_int(structure: *mut c_void, field: *const c_char, value: *mut i32) -> i32;
    fn gst_structure_get_string(structure:*mut c_void,field:*const c_char)->*const c_char;
    fn gst_structure_get_fraction(
        structure: *mut c_void,
        field: *const c_char,
        numerator: *mut i32,
        denominator: *mut i32,
    ) -> i32;
    fn gst_buffer_extract(
        buffer: *mut c_void,
        offset: usize,
        dest: *mut c_void,
        size: usize,
    ) -> usize;
    fn gst_buffer_map(
        buffer: *mut c_void,
        info: *mut crate::rdp::abi::HostGstMap,
        flags: u32,
    ) -> i32;
    fn gst_buffer_unmap(buffer: *mut c_void, info: *mut crate::rdp::abi::HostGstMap);
    pub(super) fn gst_mini_object_unref(object: *mut c_void);
    fn gst_mini_object_ref(object: *mut c_void)->*mut c_void;
    fn gst_object_unref(object: *mut c_void);
}
#[link(name = "gstapp-1.0")]
unsafe extern "C" {
    fn gst_app_sink_try_pull_sample(sink: *mut c_void, timeout: u64) -> *mut c_void;
    fn gst_app_sink_set_callbacks(
        sink: *mut c_void,
        callbacks: *mut crate::rdp::abi::HostSinkCallbacks,
        data: *mut c_void,
        destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    );
}
unsafe extern "C" {
    fn CreateEventA(
        attributes: *mut c_void,
        manual: i32,
        initial: i32,
        name: *const c_char,
    ) -> *mut c_void;
    fn SetEvent(event: *mut c_void) -> i32;
    fn ResetEvent(event: *mut c_void) -> i32;
    fn CloseHandle(event: *mut c_void) -> i32;
}
struct CaptureWake {
    event: usize,
    retain_for_preparation: bool,
    feed:std::sync::Arc<feed::Feed>,
    sample: std::sync::Mutex<std::collections::VecDeque<(usize,u64)>>,
    cadence: std::sync::Mutex<crate::cadence::Cadence>,
}
impl CaptureWake {
    fn notify_ready(&self) {
        if self.sample.lock().unwrap().iter().any(|(sample,sequence)|!self.feed.already_encoded(*sequence) && unsafe{dmabuf::sample_ready(*sample as *mut c_void)}) {
            unsafe{SetEvent(self.event as *mut c_void);}
        }
    }
    fn new(width:u32,height:u32,retain_for_preparation:bool)->Self {
        let event=unsafe{CreateEventA(ptr::null_mut(),1,0,ptr::null()) as usize};
        Self{event,retain_for_preparation,feed:std::sync::Arc::new(feed::Feed::new(event,width,height)),sample:std::sync::Mutex::default(),cadence:std::sync::Mutex::default()}
    }
    fn take(&self) -> *mut c_void {
        let mut sample = self.sample.lock().unwrap();
        unsafe { ResetEvent(self.event as *mut c_void); }
        while sample.front().is_some_and(|s|self.feed.already_encoded(s.1)) {unsafe{gst_mini_object_unref(sample.pop_front().unwrap().0 as *mut c_void);}}
        // Prefer the newest completed image. A newer DMA-BUF may already be
        // announced while its compositor render is still in flight. Keep it
        // for the next poll, including the last image before the desktop idles.
        let chosen=sample.iter().rposition(|s|unsafe{dmabuf::sample_ready(s.0 as *mut c_void)}).or_else(||sample.len().checked_sub(1));
        let Some(chosen)=chosen else{return self.feed.prepared_sample();};
        for _ in 0..chosen {unsafe{gst_mini_object_unref(sample.pop_front().unwrap().0 as *mut c_void);}}
        sample.pop_front().unwrap().0 as *mut c_void
    }
    unsafe fn offer(&self, sample: *mut c_void) {
        unsafe {
            let buffer = gst_sample_get_buffer(sample);
            if buffer.is_null() || gst_buffer_get_flags(buffer) & (crate::rdp::abi::GST_BUFFER_FLAG_CORRUPTED | crate::rdp::abi::GST_BUFFER_FLAG_GAP) != 0 {
                gst_mini_object_unref(sample);
                return;
            }
            let mut pending = self.sample.lock().unwrap();
            // CPU composition consumes the sample synchronously. Keeping a
            // second history for an unused GPU preparation worker pins scarce
            // PipeWire pool buffers even after composition has finished.
            let sequence=self.feed.offer(sample,self.retain_for_preparation);
            self.cadence.lock().unwrap().record(std::time::Instant::now());
            pending.push_back((sample as usize,sequence));
            while pending.len()>2 {gst_mini_object_unref(pending.pop_front().unwrap().0 as *mut c_void);}
            SetEvent(self.event as *mut c_void);
        }
    }
}
impl Drop for CaptureWake {
    fn drop(&mut self) {
        unsafe {
            for (sample,_) in self.sample.get_mut().unwrap().drain(..) {gst_mini_object_unref(sample as *mut c_void);}
        }
    }
}
unsafe extern "C" fn frame_available(sink: *mut c_void, data: *mut c_void) -> i32 {
    unsafe {
        let sample = gst_app_sink_try_pull_sample(sink, 0);
        if !sample.is_null() { (&*data.cast::<CaptureWake>()).offer(sample); }
    }
    0
}
pub struct Capture {
    node: u32,
    width:u32,
    height:u32,
    pipeline: *mut c_void,
    sink: *mut c_void,
    cursor: Option<super::cursor::Reader>,
    refresh_rate: std::cell::Cell<f64>,
    wake: Box<CaptureWake>,
}
/// The sample owns this read-only mapping until desktop composition finishes.
/// No GStreamer pointer crosses into an encoder worker or survives unmapping.
pub struct CapturePixels(CaptureStorage);
pub type CapturedOutput = ((u32, u32, CapturePixels), i32, i32);
enum CaptureStorage {
    Owned(Vec<u8>),
    Dma(std::sync::Arc<dmabuf::Frame>),
    Mapped {
        sample: *mut c_void,
        buffer: *mut c_void,
        info: crate::rdp::abi::HostGstMap,
        length: usize,
    },
}
impl std::ops::Deref for CapturePixels {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match &self.0 {
            CaptureStorage::Owned(bytes) => bytes,
            CaptureStorage::Dma(frame) => frame.pixels(),
            CaptureStorage::Mapped { info, length, .. } => unsafe {
                std::slice::from_raw_parts(info.data, *length)
            },
        }
    }
}
impl CapturePixels {
    pub fn dma(&self)->Option<std::sync::Arc<dmabuf::Frame>> {
        if let CaptureStorage::Dma(frame)=&self.0 {Some(frame.clone())} else {None}
    }
    pub fn owned(bytes: Vec<u8>) -> Self {
        Self(CaptureStorage::Owned(bytes))
    }
    unsafe fn map(sample: *mut c_void, buffer: *mut c_void, length: usize) -> Option<Self> {
        unsafe {
            let mut info: crate::rdp::abi::HostGstMap = crate::rdp::abi::zero();
            if gst_buffer_map(buffer, &mut info, 1) == 0 {
                return None;
            }
            if info.data.is_null() || info.size < length {
                gst_buffer_unmap(buffer, &mut info);
                return None;
            }
            Some(Self(CaptureStorage::Mapped {
                sample,
                buffer,
                info,
                length,
            }))
        }
    }
    pub fn into_vec(mut self) -> Vec<u8> {
        if let CaptureStorage::Owned(bytes) = &mut self.0 {
            std::mem::take(bytes)
        } else {
            self.to_vec()
        }
    }
}
impl Drop for CapturePixels {
    fn drop(&mut self) {
        if let CaptureStorage::Mapped {
            sample,
            buffer,
            info,
            ..
        } = &mut self.0
        {
            unsafe {
                gst_buffer_unmap(*buffer, info);
                gst_mini_object_unref(*sample);
            }
        }
    }
}
impl Capture {
    pub fn new(node: u32, width:u32, height:u32) -> Result<Self, String> {
        unsafe {
            gst_init(ptr::null_mut(), ptr::null_mut());
            for name in [c"pipewiresrc", c"videoconvert", c"appsink"] {
                let factory = gst_element_factory_find(name.as_ptr());
                if factory.is_null() {
                    return Err(format!(
                        "Missing capture plugin: {}",
                        name.to_string_lossy()
                    ));
                }
                gst_object_unref(factory);
            }
            let desc=if std::env::var("FNRDP_HOST_DMABUF").as_deref()==Ok("1") {
                let modifier=capture_modifier();
                let format=if modifier==0 {"XR24".to_owned()}else{format!("XR24:0x{modifier:016x}")};
                format!("pipewiresrc path={node} do-timestamp=true min-buffers=4 ! video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format={format},width={width},height={height},framerate=0/1 ! appsink name=frames max-buffers=1 drop=true sync=false")
            } else {format!("pipewiresrc path={node} do-timestamp=true min-buffers=4 ! videoconvert ! video/x-raw,format=BGRx ! appsink name=frames max-buffers=1 drop=true sync=false")};
            let desc=CString::new(desc).unwrap();
            let pipeline = gst_parse_launch(desc.as_ptr(), ptr::null_mut());
            if pipeline.is_null() {
                return Err("GStreamer PipeWire capture plugin is unavailable".into());
            }
            let sink = gst_bin_get_by_name(pipeline, c"frames".as_ptr());
            if sink.is_null() {
                gst_object_unref(pipeline);
                return Err("Capture sink unavailable".into());
            }
            let mut capture = Self {
                node,
                width,height,
                pipeline,
                sink,
                cursor: None,
                refresh_rate: std::cell::Cell::new(60.0),
                wake: Box::new(CaptureWake::new(width,height,std::env::var("FNRDP_HOST_DMABUF").as_deref()==Ok("1"))),
            };
            if capture.wake.event == 0 {
                return Err("Cannot create capture notification".into());
            }
            let mut callbacks: crate::rdp::abi::HostSinkCallbacks = crate::rdp::abi::zero();
            callbacks.new_sample = Some(frame_available);
            gst_app_sink_set_callbacks(sink, &mut callbacks, (&mut *capture.wake as *mut CaptureWake).cast(), None);
            if gst_element_set_state(pipeline, 4) == 0 {
                return Err("Cannot start PipeWire capture".into());
            }
            match super::cursor::Reader::new(node) {
                Ok(cursor) => capture.cursor = Some(cursor),
                Err(error) => eprintln!("Remote pointer shapes unavailable: {error}"),
            }
            Ok(capture)
        }
    }
    pub fn cursor(&self) -> Option<Option<std::sync::Arc<super::cursor::Shape>>> {
        self.cursor.as_ref().and_then(|cursor| cursor.current())
    }
    pub fn refresh_rate(&self) -> f64 {
        self.refresh_rate.get()
    }
    pub fn cadence(&self) -> (f64,u64) {
        let cadence=self.wake.cadence.lock().unwrap();
        (cadence.rate(std::time::Instant::now()),cadence.total)
    }
    pub fn event(&self) -> *mut c_void {
        self.wake.notify_ready();
        self.wake.event as *mut c_void
    }
    pub fn node(&self) -> u32 {
        self.node
    }
    pub fn width(&self)->u32{self.width}
    pub fn height(&self)->u32{self.height}
    pub fn frame(&self) -> Option<(u32, u32, CapturePixels)> {
        unsafe {
            let sample = self.wake.take();
            if sample.is_null() {
                return None;
            }
            let buffer = gst_sample_get_buffer(sample);
            // KWin also emits cursor-only buffers. Their video payload is
            // explicitly invalid and must never overwrite the last image.
            if buffer.is_null()
                || gst_buffer_get_flags(buffer)
                    & (crate::rdp::abi::GST_BUFFER_FLAG_CORRUPTED
                        | crate::rdp::abi::GST_BUFFER_FLAG_GAP)
                    != 0
            {
                gst_mini_object_unref(sample);
                return None;
            }
            let caps = gst_sample_get_caps(sample);
            let structure = gst_caps_get_structure(caps, 0);
            let (mut w, mut h) = (0, 0);
            let (mut numerator, mut denominator) = (0, 0);
            if gst_structure_get_fraction(
                structure,
                c"max-framerate".as_ptr(),
                &mut numerator,
                &mut denominator,
            ) != 0
                && denominator > 0
            {
                let rate = f64::from(numerator) / f64::from(denominator);
                if (24.0..=360.0).contains(&rate) {
                    self.refresh_rate.set(rate);
                }
            }
            gst_structure_get_int(structure, c"width".as_ptr(), &mut w);
            gst_structure_get_int(structure, c"height".as_ptr(), &mut h);
            let result = if w > 0
                && h > 0
                && w <= 16384
                && h <= 16384
                && (w as u64 * h as u64) <= 33554432
            {
                let length = w as usize * h as usize * 4;
                if std::env::var("FNRDP_HOST_DMABUF").as_deref()==Ok("1")
                    && let Some(mut frame)=dmabuf::Frame::new(sample,buffer,w as u32,h as u32) {
                    frame.source=Some(std::sync::Arc::downgrade(&self.wake.feed));
                    return Some((w as u32,h as u32,CapturePixels(CaptureStorage::Dma(std::sync::Arc::new(frame)))));
                }
                if let Some(pixels) = CapturePixels::map(sample, buffer, length) {
                    return Some((w as u32, h as u32, pixels));
                }
                // Preserve capture compatibility if a driver cannot map it.
                let mut bytes = vec![0u8; length];
                let n = gst_buffer_extract(buffer, 0, bytes.as_mut_ptr().cast(), bytes.len());
                (n == bytes.len()).then_some((w as u32, h as u32, CapturePixels::owned(bytes)))
            } else {
                None
            };
            gst_mini_object_unref(sample);
            result
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.cursor.take();
        unsafe {
            gst_element_set_state(self.pipeline, 1);
            gst_object_unref(self.sink);
            gst_object_unref(self.pipeline);
        }
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    unsafe extern "C" {
        fn gst_buffer_set_flags(buffer: *mut c_void, flags: u32) -> i32;
        fn gst_buffer_new_allocate(
            allocator: *mut c_void,
            size: usize,
            params: *mut c_void,
        ) -> *mut c_void;
        fn gst_buffer_fill(
            buffer: *mut c_void,
            offset: usize,
            source: *const u8,
            size: usize,
        ) -> usize;
        fn gst_sample_new(
            buffer: *mut c_void,
            caps: *mut c_void,
            segment: *mut c_void,
            info: *mut c_void,
        ) -> *mut c_void;
        fn gst_dmabuf_allocator_new()->*mut c_void;
        fn gst_dmabuf_allocator_alloc(allocator:*mut c_void,fd:i32,size:usize)->*mut c_void;
        fn gst_buffer_append_memory(buffer:*mut c_void,memory:*mut c_void);
        fn eventfd(initial:u32,flags:i32)->i32;
        fn dup(fd:i32)->i32;
        fn write(fd:i32,bytes:*const c_void,size:usize)->isize;
        fn close(fd:i32)->i32;
        fn WaitForSingleObject(event:*mut c_void,timeout:u32)->u32;
        fn gst_mini_object_weak_ref(object:*mut c_void,notify:unsafe extern "C" fn(*mut c_void,*mut c_void),data:*mut c_void);
    }
    #[test]
    fn cpu_capture_returns_pool_buffers_without_waiting_for_another_update() {
        use std::sync::atomic::{AtomicBool,Ordering};
        unsafe extern "C" fn released(data:*mut c_void,_:*mut c_void) {
            unsafe { &*data.cast::<AtomicBool>() }.store(true,Ordering::Release);
        }
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,false);
            for _ in 0..8 {
                let returned=AtomicBool::new(false);
                let buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
                gst_mini_object_weak_ref(buffer,released,(&returned as *const AtomicBool).cast_mut().cast());
                let sample=gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
                gst_mini_object_unref(buffer);
                wake.offer(sample);
                assert!(!returned.load(Ordering::Acquire));
                let frame=wake.take();assert_eq!(frame,sample);
                gst_mini_object_unref(frame);
                assert!(returned.load(Ordering::Acquire),"CPU capture must return the final pool buffer while idle");
                assert!(wake.take().is_null());
            }
        }
    }
    #[test]
    fn completed_image_can_precede_a_pending_gpu_image_without_losing_the_final_frame() {
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let old_buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            let old=gst_sample_new(old_buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            // An eventfd supplies a controllable readiness signal. This test
            // never maps its bytes or submits it to a GPU.
            let signal=eventfd(0,0x80000);assert!(signal>=0);
            let allocator=gst_dmabuf_allocator_new();assert!(!allocator.is_null());
            let memory=gst_dmabuf_allocator_alloc(allocator,dup(signal),16);assert!(!memory.is_null());
            let buffer=gst_buffer_new_allocate(ptr::null_mut(),0,ptr::null_mut());
            gst_buffer_append_memory(buffer,memory);
            let latest=gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,true);
            wake.offer(old);wake.offer(latest);
            assert_eq!(wake.take(),old);
            wake.notify_ready();
            assert_eq!(WaitForSingleObject(wake.event as *mut c_void,0),0x102,"An unfinished GPU image must not make the loop spin");
            let value=1u64;assert_eq!(write(signal,(&value as *const u64).cast(),8),8);
            wake.notify_ready();
            assert_eq!(WaitForSingleObject(wake.event as *mut c_void,0),0,"A retained GPU image must wake the next loop once ready");
            assert_eq!(wake.take(),latest);
            wake.notify_ready();
            assert_eq!(WaitForSingleObject(wake.event as *mut c_void,0),0x102);
            assert!(wake.take().is_null());
            gst_mini_object_unref(old);gst_mini_object_unref(latest);
            gst_mini_object_unref(old_buffer);gst_mini_object_unref(buffer);
            gst_object_unref(allocator);close(signal);
        }
    }
    #[test]
    fn prepared_final_frame_wakes_capture_without_another_compositor_update() {
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            let sample=gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,true);wake.offer(sample);
            let first=wake.take();assert_eq!(first,sample);
            assert!(wake.take().is_null());
            wake.feed.mark_prepared(true);
            let final_frame=wake.take();assert_eq!(final_frame,sample);
            wake.feed.encoded(1);wake.feed.mark_prepared(false);
            assert!(wake.take().is_null());
            gst_mini_object_unref(first);gst_mini_object_unref(final_frame);gst_mini_object_unref(buffer);
        }
    }
    #[test]
    fn samples_already_consumed_by_gpu_preparation_cannot_restart_an_idle_encode() {
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            let sample=gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,true);wake.offer(sample);wake.feed.encoded(1);
            assert!(wake.take().is_null());gst_mini_object_unref(buffer);
        }
    }
    #[test]
    fn capture_preparation_wait_can_be_stopped_while_the_desktop_is_idle() {
        use std::sync::{Arc,atomic::{AtomicBool,Ordering},mpsc};
        let wake=CaptureWake::new(0,0,true);let feed=wake.feed.clone();
        let stop=Arc::new(AtomicBool::new(false));let stopping=stop.clone();
        let (done,finished)=mpsc::channel();
        let thread=std::thread::spawn(move||{assert!(feed.next(0,&stopping).is_none());done.send(()).unwrap();});
        stop.store(true,Ordering::Release);wake.feed.wake();
        finished.recv_timeout(std::time::Duration::from_secs(1)).expect("Idle preparation must not block session cleanup");
        thread.join().unwrap();
    }
    #[test]
    fn idle_refresh_can_prepare_the_cached_image_without_waiting_for_mouse_motion() {
        use std::sync::atomic::AtomicBool;
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            let sample=gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,true);wake.offer(sample);
            let stopping=AtomicBool::new(false);
            let initial=wake.feed.next(0,&stopping).unwrap();assert_eq!(initial.sequence,1);
            wake.feed.encoded(1);wake.feed.request_latest(1);
            let refreshed=wake.feed.next(1,&stopping).unwrap();assert_eq!(refreshed.sequence,2);
            gst_mini_object_unref(buffer);
        }
    }
    #[test]
    fn cursor_only_samples_cannot_replace_a_pending_desktop_image() {
        unsafe {
            gst_init(ptr::null_mut(),ptr::null_mut());
            let buffer=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            let gap=gst_buffer_new_allocate(ptr::null_mut(),16,ptr::null_mut());
            gst_buffer_fill(buffer,0,[37u8;16].as_ptr(),16);
            gst_buffer_set_flags(gap,crate::rdp::abi::GST_BUFFER_FLAG_GAP);
            let sample= gst_sample_new(buffer,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let cursor= gst_sample_new(gap,ptr::null_mut(),ptr::null_mut(),ptr::null_mut());
            let wake=CaptureWake::new(0,0,true);
            wake.offer(sample);wake.offer(cursor);
            assert_eq!(wake.take(),sample);
            assert!(wake.take().is_null());
            let mut pixels=[0u8;16];
            assert_eq!(gst_buffer_extract(gst_sample_get_buffer(sample),0,pixels.as_mut_ptr().cast(),16),16);
            assert_eq!(pixels,[37u8;16]);
            gst_mini_object_unref(sample);gst_mini_object_unref(buffer);gst_mini_object_unref(gap);
        }
    }
    #[test]
    fn capture_mapping_retains_sample_until_last_read_and_releases_it_afterwards() {
        unsafe {
            gst_init(ptr::null_mut(), ptr::null_mut());
            let buffer = gst_buffer_new_allocate(ptr::null_mut(), 16, ptr::null_mut());
            assert!(!buffer.is_null());
            let pixels = [37u8; 16];
            assert_eq!(
                gst_buffer_fill(buffer, 0, pixels.as_ptr(), pixels.len()),
                16
            );
            let sample = gst_sample_new(buffer, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            assert!(!sample.is_null());
            assert!(CapturePixels::map(sample, buffer, 17).is_none());
            let mapped = CapturePixels::map(sample, buffer, 16).unwrap();
            assert_eq!(&*mapped, &pixels);
            assert_eq!(mapped.into_vec(), pixels);
            // The sample and its mapping are now released; the original
            // buffer reference must be writable again.
            assert_eq!(gst_buffer_fill(buffer, 0, [91u8; 16].as_ptr(), 16), 16);
            gst_mini_object_unref(buffer);
        }
        let owned = vec![7u8; 16];
        let address = owned.as_ptr();
        let returned = CapturePixels::owned(owned).into_vec();
        assert_eq!(returned.as_ptr(), address);
    }
}
