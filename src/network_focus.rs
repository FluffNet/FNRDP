//! Optional client-side network integration. The GUI never waits for the bus,
//! changes saved network profiles, or needs elevated privileges.
use std::{
    ffi::c_void,
    ptr,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub(crate) mod service;

struct Focus {
    wanted: Mutex<bool>,
    changed: Condvar,
    available: AtomicBool,
}
static FOCUS: OnceLock<Arc<Focus>> = OnceLock::new();

pub fn update(enabled: bool) -> crate::json::J {
    if enabled || FOCUS.get().is_some() {
        let focus = FOCUS.get_or_init(|| {
            let state = Arc::new(Focus {
                wanted: Mutex::new(false),
                changed: Condvar::new(),
                available: AtomicBool::new(false),
            });
            let worker = state.clone();
            std::thread::spawn(move || run(worker));
            state
        });
        let mut wanted = focus.wanted.lock().unwrap();
        if *wanted != enabled {
            *wanted = enabled;
            focus.changed.notify_one();
        }
    }
    crate::json::J::obj([
        ("requested", enabled.into()),
        (
            "available",
            FOCUS
                .get()
                .is_some_and(|s| s.available.load(Ordering::Relaxed))
                .into(),
        ),
    ])
}

fn run(focus: Arc<Focus>) {
    let mut bus = None;
    loop {
        let mut wanted = focus.wanted.lock().unwrap();
        if !*wanted {
            drop(wanted);
            if let Some(connection) = bus.take() {
                let _ = call(connection, false);
            }
            // Closing the connection also releases the helper's owner-bound
            // lease if the explicit release could not be delivered.
            focus.available.store(false, Ordering::Relaxed);
            wanted = focus.wanted.lock().unwrap();
            while !*wanted {
                wanted = focus.changed.wait(wanted).unwrap();
            }
        }
        drop(wanted);
        if bus.is_none() {
            bus = Bus::open();
        }
        let ready = bus.take().and_then(|connection| call(connection, true));
        focus.available.store(ready.is_some(), Ordering::Relaxed);
        bus = ready;
        let wanted = focus.wanted.lock().unwrap();
        if *wanted {
            drop(
                focus
                    .changed
                    .wait_timeout(wanted, Duration::from_secs(5))
                    .unwrap(),
            );
        }
    }
}

#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> i32;
    fn dbus_bus_get_private(kind: i32, error: *mut c_void) -> *mut c_void;
    fn dbus_connection_set_exit_on_disconnect(bus: *mut c_void, enabled: i32);
    fn dbus_connection_close(bus: *mut c_void);
    fn dbus_connection_unref(bus: *mut c_void);
    fn dbus_message_new_method_call(
        destination: *const std::ffi::c_char,
        path: *const std::ffi::c_char,
        interface: *const std::ffi::c_char,
        member: *const std::ffi::c_char,
    ) -> *mut c_void;
    fn dbus_message_set_auto_start(message: *mut c_void, enabled: i32);
    fn dbus_message_append_args(message: *mut c_void, first: i32, ...) -> i32;
    fn dbus_connection_send_with_reply_and_block(
        bus: *mut c_void,
        message: *mut c_void,
        timeout: i32,
        error: *mut c_void,
    ) -> *mut c_void;
    fn dbus_message_get_type(message: *mut c_void) -> i32;
    fn dbus_message_unref(message: *mut c_void);
}
struct Bus(*mut c_void);
impl Bus {
    fn open() -> Option<Self> {
        unsafe {
            dbus_threads_init_default();
            let bus = dbus_bus_get_private(1, ptr::null_mut());
            if bus.is_null() {
                return None;
            }
            dbus_connection_set_exit_on_disconnect(bus, 0);
            Some(Self(bus))
        }
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            dbus_connection_close(self.0);
            dbus_connection_unref(self.0);
        }
    }
}
fn call(bus: Bus, focused: bool) -> Option<Bus> {
    unsafe {
        let message = dbus_message_new_method_call(
            c"com.flufflinux.FNRDP.Network".as_ptr(),
            c"/com/flufflinux/FNRDP/Network".as_ptr(),
            c"com.flufflinux.FNRDP.Network".as_ptr(),
            c"SetRemoteDesktopFocused".as_ptr(),
        );
        if message.is_null() {
            return None;
        }
        // The packaged on-demand service is independent of host enablement.
        dbus_message_set_auto_start(message, 1);
        let value = i32::from(focused);
        let appended = dbus_message_append_args(message, b'b' as i32, &value, 0);
        let reply = if appended != 0 {
            dbus_connection_send_with_reply_and_block(bus.0, message, 500, ptr::null_mut())
        } else {
            ptr::null_mut()
        };
        dbus_message_unref(message);
        if reply.is_null() {
            return None;
        }
        let success = dbus_message_get_type(reply) == 2;
        dbus_message_unref(reply);
        success.then_some(bus)
    }
}
