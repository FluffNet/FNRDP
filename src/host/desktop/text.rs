//! Layout-independent committed text on the authenticated desktop's session bus.
//! Physical keys, shortcuts and game input keep using the existing key path.
use std::{
    ffi::{c_char, c_void},
    ptr,
    time::{Duration, Instant},
};
type Object = *mut c_void;
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> i32;
    fn dbus_bus_get_private(kind: i32, error: Object) -> Object;
    fn dbus_connection_set_exit_on_disconnect(bus: Object, enabled: i32);
    fn dbus_connection_close(bus: Object);
    fn dbus_connection_unref(bus: Object);
    fn dbus_message_new_method_call(
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        method: *const c_char,
    ) -> Object;
    fn dbus_message_append_args(message: Object, kind: i32, ...) -> i32;
    fn dbus_message_get_args(message: Object, error: Object, kind: i32, ...) -> i32;
    fn dbus_connection_send_with_reply_and_block(
        bus: Object,
        message: Object,
        timeout: i32,
        error: Object,
    ) -> Object;
    fn dbus_message_unref(message: Object);
}
#[link(name = "ei")]
unsafe extern "C" {
    fn ei_new_sender(data: Object) -> Object;
    fn ei_configure_name(context: Object, name: *const c_char);
    fn ei_setup_backend_fd(context: Object, fd: i32) -> i32;
    fn ei_unref(context: Object) -> Object;
    fn ei_dispatch(context: Object);
    fn ei_get_event(context: Object) -> Object;
    fn ei_event_get_type(event: Object) -> u32;
    fn ei_event_get_seat(event: Object) -> Object;
    fn ei_event_get_device(event: Object) -> Object;
    fn ei_event_unref(event: Object) -> Object;
    fn ei_seat_has_capability(seat: Object, cap: u32) -> bool;
    fn ei_seat_bind_capabilities(seat: Object, ...);
    fn ei_device_has_capability(device: Object, cap: u32) -> bool;
    fn ei_device_ref(device: Object) -> Object;
    fn ei_device_unref(device: Object) -> Object;
    fn ei_device_start_emulating(device: Object, sequence: u32);
    fn ei_device_stop_emulating(device: Object);
    fn ei_device_text_utf8_with_length(device: Object, text: *const c_char, length: usize);
    fn ei_device_frame(device: Object, time: u64);
    fn ei_now(context: Object) -> u64;
}
const TEXT: u32 = 1 << 6;
pub struct TextInput {
    bus: Object,
    context: Object,
    device: Object,
    sequence: u32,
    dead: bool,
}
impl TextInput {
    pub fn connect() -> Result<Self, &'static str> {
        let mut s = Self {
            bus: ptr::null_mut(),
            context: ptr::null_mut(),
            device: ptr::null_mut(),
            sequence: 0,
            dead: false,
        };
        unsafe {
            dbus_threads_init_default();
            s.bus = dbus_bus_get_private(0, ptr::null_mut());
            if s.bus.is_null() {
                return Err("desktop session bus unavailable");
            }
            dbus_connection_set_exit_on_disconnect(s.bus, 0);
            let request = dbus_message_new_method_call(
                c"org.kde.KWin".as_ptr(),
                c"/org/kde/KWin/EIS/RemoteDesktop".as_ptr(),
                c"org.kde.KWin.EIS.RemoteDesktop".as_ptr(),
                c"connectToEIS".as_ptr(),
            );
            if request.is_null() {
                return Err("cannot allocate text-input request");
            }
            let capabilities = 1i32;
            let appended =
                dbus_message_append_args(request, 105, &capabilities as *const i32, 0i32);
            let reply = if appended != 0 {
                dbus_connection_send_with_reply_and_block(s.bus, request, 1000, ptr::null_mut())
            } else {
                ptr::null_mut()
            };
            dbus_message_unref(request);
            if reply.is_null() {
                return Err("KWin text-input connection unavailable");
            }
            let mut fd = -1i32;
            let mut cookie = 0i32;
            let parsed = dbus_message_get_args(
                reply,
                ptr::null_mut(),
                104,
                &mut fd as *mut i32,
                105,
                &mut cookie as *mut i32,
                0i32,
            );
            dbus_message_unref(reply);
            if parsed == 0 || fd < 0 {
                return Err("invalid KWin text-input reply");
            }
            // D-Bus duplicates the received descriptor; libei takes ownership on setup.
            use std::os::fd::{FromRawFd, IntoRawFd};
            let fd = std::os::fd::OwnedFd::from_raw_fd(fd);
            s.context = ei_new_sender(ptr::null_mut());
            if s.context.is_null() {
                return Err("cannot allocate text-input context");
            }
            ei_configure_name(s.context, c"FNRDP authenticated text".as_ptr());
            if ei_setup_backend_fd(s.context, fd.into_raw_fd()) < 0 {
                return Err("cannot configure text-input connection");
            }
        }
        let started = Instant::now();
        while s.device.is_null() && !s.dead && started.elapsed() < Duration::from_secs(1) {
            s.dispatch();
            if s.device.is_null() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        if s.dead || s.device.is_null() {
            return Err("compositor does not provide Unicode text input");
        }
        Ok(s)
    }
    fn dispatch(&mut self) {
        unsafe {
            ei_dispatch(self.context);
            loop {
                let event = ei_get_event(self.context);
                if event.is_null() {
                    break;
                }
                let device = ei_event_get_device(event);
                match ei_event_get_type(event) {
                    2 => self.dead = true,
                    3 => {
                        let seat = ei_event_get_seat(event);
                        if !seat.is_null() && ei_seat_has_capability(seat, TEXT) {
                            ei_seat_bind_capabilities(seat, TEXT, 0u32);
                        } else {
                            self.dead = true;
                        }
                    }
                    6 | 7 => {
                        if !self.device.is_null() && device == self.device {
                            ei_device_unref(self.device);
                            self.device = ptr::null_mut();
                        }
                    }
                    8 => {
                        if !device.is_null() && ei_device_has_capability(device, TEXT) {
                            if !self.device.is_null() {
                                ei_device_unref(self.device);
                            }
                            self.device = ei_device_ref(device);
                            self.sequence = self.sequence.wrapping_add(1);
                            ei_device_start_emulating(device, self.sequence);
                        }
                    }
                    _ => {}
                }
                ei_event_unref(event);
            }
        }
    }
    pub fn send(&mut self, code: u32) -> bool {
        let Some(c) = char::from_u32(code).filter(|c| *c != '\0') else {
            return false;
        };
        self.dispatch();
        if self.dead || self.device.is_null() {
            return false;
        }
        let mut bytes = [0u8; 5];
        let text = c.encode_utf8(&mut bytes);
        unsafe {
            ei_device_text_utf8_with_length(self.device, text.as_ptr().cast(), text.len());
            ei_device_frame(self.device, ei_now(self.context));
            ei_dispatch(self.context);
        }
        true
    }
}
impl Drop for TextInput {
    fn drop(&mut self) {
        unsafe {
            if !self.device.is_null() {
                if !self.dead {
                    ei_device_stop_emulating(self.device);
                    ei_dispatch(self.context);
                }
                ei_device_unref(self.device);
            }
            if !self.context.is_null() {
                ei_unref(self.context);
            }
            if !self.bus.is_null() {
                dbus_connection_close(self.bus);
                dbus_connection_unref(self.bus);
            }
        }
    }
}
