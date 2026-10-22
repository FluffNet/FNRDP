//! Root-free test input for an explicitly selected, owned VM compositor.
//! Uses the same public KDE fake-input protocol as the FNRDP host.
use std::{
    ffi::{CStr, c_char, c_void},
    io::{Read, Write},
    os::unix::net::UnixStream,
    ptr, thread,
    time::Duration,
};
#[repr(C)]
struct Message {
    name: *const c_char,
    signature: *const c_char,
    types: *const c_void,
}
unsafe impl Sync for Message {}
#[repr(C)]
struct Interface {
    name: *const c_char,
    version: i32,
    methods: i32,
    requests: *const Message,
    events: i32,
    signals: *const Message,
}
unsafe impl Sync for Interface {}
const fn msg(name: &'static CStr, sig: &'static CStr) -> Message {
    Message {
        name: name.as_ptr(),
        signature: sig.as_ptr(),
        types: ptr::null(),
    }
}
static REQUESTS: [Message; 13] = [
    msg(c"authenticate", c"ss"),
    msg(c"pointer_motion", c"ff"),
    msg(c"button", c"uu"),
    msg(c"axis", c"uf"),
    msg(c"touch_down", c"2uff"),
    msg(c"touch_motion", c"2uff"),
    msg(c"touch_up", c"2u"),
    msg(c"touch_cancel", c"2"),
    msg(c"touch_frame", c"2"),
    msg(c"pointer_motion_absolute", c"3ff"),
    msg(c"keyboard_key", c"4uu"),
    msg(c"destroy", c"5"),
    msg(c"keyboard_keysym", c"6uu"),
];
static INPUT: Interface = Interface {
    name: c"org_kde_kwin_fake_input".as_ptr(),
    version: 6,
    methods: 13,
    requests: REQUESTS.as_ptr(),
    events: 0,
    signals: ptr::null(),
};
#[link(name = "wayland-client")]
unsafe extern "C" {
    static wl_registry_interface: Interface;
    fn wl_display_connect(name: *const c_char) -> *mut c_void;
    fn wl_display_roundtrip(display: *mut c_void) -> i32;
    fn wl_display_disconnect(display: *mut c_void);
    fn wl_proxy_add_listener(
        proxy: *mut c_void,
        listener: *const *const c_void,
        data: *mut c_void,
    ) -> i32;
    fn wl_proxy_marshal_flags(
        proxy: *mut c_void,
        opcode: u32,
        interface: *const Interface,
        version: u32,
        flags: u32,
        ...
    ) -> *mut c_void;
    fn wl_proxy_destroy(proxy: *mut c_void);
}
unsafe extern "C" fn global(
    data: *mut c_void,
    registry: *mut c_void,
    id: u32,
    name: *const c_char,
    version: u32,
) {
    unsafe {
        if CStr::from_ptr(name) == c"org_kde_kwin_fake_input" && version >= 6 {
            *data.cast::<*mut c_void>() = wl_proxy_marshal_flags(
                registry,
                0,
                &INPUT,
                6,
                0,
                id,
                INPUT.name,
                6u32,
                ptr::null::<c_void>(),
            );
        }
    }
}
unsafe extern "C" fn removed(_: *mut c_void, _: *mut c_void, _: u32) {}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() == 2 || args.len() == 4 || args.len() == 5,
        "Specify the owned test compositor socket, optionally --circle SECONDS [RADIUS], --position X Y, --relative-position X Y or --click X Y"
    );
    let click = args.len() == 5 && (args[2] == "--click" || args[2] == "--relative-click");
    let relative_position =
        args.len() == 5 && (args[2] == "--relative-position" || args[2] == "--relative-click");
    let position = (args.len() == 5 && (args[2] == "--position" || click || relative_position))
        .then(|| {
            (
                args[3].parse::<i32>().unwrap().clamp(-32767, 32767),
                args[4].parse::<i32>().unwrap().clamp(-32767, 32767),
            )
        });
    let radius = if position.is_some() {
        480.0
    } else {
        args.get(4)
            .map_or(480.0, |v| v.parse::<f64>().unwrap().clamp(30.0, 4000.0))
    };
    let hold = (args.len() == 4 && args[2] == "--hold")
        .then(|| args[3].parse::<u64>().unwrap().clamp(1, 600));
    let circle = (args.len() >= 4 && position.is_none() && hold.is_none()).then(|| {
        assert_eq!(args[2], "--circle");
        args[3].parse::<u64>().unwrap().clamp(1, 120)
    });
    let name = std::ffi::CString::new(args[1].as_str()).unwrap();
    unsafe {
        let display = wl_display_connect(name.as_ptr());
        assert!(!display.is_null());
        let registry = wl_proxy_marshal_flags(
            display,
            1,
            &wl_registry_interface,
            1,
            0,
            ptr::null::<c_void>(),
        );
        let listeners = [global as *const c_void, removed as *const c_void];
        let mut input: *mut c_void = ptr::null_mut();
        wl_proxy_add_listener(
            registry,
            listeners.as_ptr(),
            (&mut input as *mut *mut c_void).cast(),
        );
        wl_display_roundtrip(display);
        assert!(!input.is_null(), "Test input protocol unavailable");
        wl_proxy_marshal_flags(
            input,
            0,
            ptr::null(),
            6,
            0,
            c"FNRDP Mouse Lab".as_ptr(),
            c"Owned VM relative-motion test".as_ptr(),
        );
        wl_display_roundtrip(display);
        if let Some((x, y)) = position {
            if relative_position {
                let endpoint = format!(
                    "{}/{}.fnrdp-pointer",
                    std::env::var("XDG_RUNTIME_DIR").unwrap(),
                    args[1]
                );
                let mut stream = UnixStream::connect(endpoint).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_millis(100)))
                    .unwrap();
                let mut query = [0; 16];
                query[..5].copy_from_slice(b"FNPQ\x01");
                stream.write_all(&query).unwrap();
                loop {
                    let mut bytes = [0; 16];
                    stream.read_exact(&mut bytes).unwrap();
                    if &bytes[..4] == b"FNPL" {
                        continue;
                    }
                    assert_eq!(&bytes[..5], b"FNPP\x01");
                    assert_eq!(
                        bytes[5], 0,
                        "Release capture before positioning the desktop"
                    );
                    let current_x = i32::from_le_bytes(bytes[8..12].try_into().unwrap());
                    let current_y = i32::from_le_bytes(bytes[12..].try_into().unwrap());
                    wl_proxy_marshal_flags(
                        input,
                        1,
                        ptr::null(),
                        6,
                        0,
                        x * 256 - current_x,
                        y * 256 - current_y,
                    );
                    break;
                }
            } else {
                wl_proxy_marshal_flags(input, 9, ptr::null(), 6, 0, x * 256, y * 256);
            }
            if click {
                wl_proxy_marshal_flags(input, 2, ptr::null(), 6, 0, 0x110u32, 1u32);
                wl_display_roundtrip(display);
                wl_proxy_marshal_flags(input, 2, ptr::null(), 6, 0, 0x110u32, 0u32);
            }
        } else if let Some(seconds) = hold {
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_secs(seconds) {
                wl_display_roundtrip(display);
                thread::sleep(Duration::from_millis(100));
            }
        } else if let Some(seconds) = circle {
            let start = std::time::Instant::now();
            let mut previous = (0i32, 0i32);
            while start.elapsed() < Duration::from_secs(seconds) {
                let phase = start.elapsed().as_secs_f64() * std::f64::consts::TAU / 3.0;
                let position = (
                    (phase.sin() * radius * 256.0).round() as i32,
                    ((1.0 - phase.cos()) * 120.0 * 256.0).round() as i32,
                );
                wl_proxy_marshal_flags(
                    input,
                    1,
                    ptr::null(),
                    6,
                    0,
                    position.0 - previous.0,
                    position.1 - previous.1,
                );
                previous = position;
                wl_display_roundtrip(display);
                thread::sleep(Duration::from_millis(8));
            }
            wl_proxy_marshal_flags(input, 1, ptr::null(), 6, 0, -previous.0, -previous.1);
        } else {
            for _ in 0..120 {
                wl_proxy_marshal_flags(input, 1, ptr::null(), 6, 0, 3i32 * 256, -256i32);
                wl_display_roundtrip(display);
                thread::sleep(Duration::from_millis(8));
            }
        }
        wl_proxy_marshal_flags(input, 11, ptr::null(), 6, 1);
        wl_proxy_destroy(registry);
        wl_display_roundtrip(display);
        wl_display_disconnect(display);
    }
    if let Some((x, y)) = position {
        println!("ROOT_FREE_NATIVE_POSITION x={x} y={y}");
    } else if let Some(seconds) = hold {
        println!("ROOT_FREE_NATIVE_DEVICE seconds={seconds}");
    } else if let Some(seconds) = circle {
        println!("ROOT_FREE_NATIVE_CIRCLE seconds={seconds} net_dx=0 net_dy=0");
    } else {
        println!("ROOT_FREE_NATIVE_MOTION dx=360 dy=-120 reports=120");
    }
}
