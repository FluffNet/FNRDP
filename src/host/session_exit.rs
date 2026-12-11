//! Observe explicit seat switching and the captured compositor's lifetime.
//! The privileged observer sees only SwitchToGreeter calls, never credentials.
use crate::rdp::abi::DbusIter;
use std::{
    ffi::{CStr, c_char, c_void},
    process::Command,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
#[link(name = "dbus-1")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> i32;
    fn dbus_bus_get_private(kind: i32, error: *mut c_void) -> *mut c_void;
    fn dbus_connection_set_exit_on_disconnect(bus: *mut c_void, enabled: i32);
    fn dbus_connection_close(bus: *mut c_void);
    fn dbus_connection_unref(bus: *mut c_void);
    fn dbus_connection_read_write(bus: *mut c_void, timeout: i32) -> i32;
    fn dbus_connection_pop_message(bus: *mut c_void) -> *mut c_void;
    fn dbus_bus_add_match(bus: *mut c_void, rule: *const c_char, error: *mut c_void);
    fn dbus_bus_get_unix_user(
        bus: *mut c_void,
        name: *const c_char,
        error: *mut c_void,
    ) -> std::ffi::c_ulong;
    fn dbus_message_new_method_call(
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        member: *const c_char,
    ) -> *mut c_void;
    fn dbus_connection_send_with_reply_and_block(
        bus: *mut c_void,
        message: *mut c_void,
        timeout: i32,
        error: *mut c_void,
    ) -> *mut c_void;
    fn dbus_message_get_type(message: *mut c_void) -> i32;
    fn dbus_message_get_sender(message: *mut c_void) -> *const c_char;
    fn dbus_message_get_path(message: *mut c_void) -> *const c_char;
    fn dbus_message_is_method_call(
        message: *mut c_void,
        interface: *const c_char,
        member: *const c_char,
    ) -> i32;
    fn dbus_message_is_signal(
        message: *mut c_void,
        interface: *const c_char,
        member: *const c_char,
    ) -> i32;
    fn dbus_message_get_args(message: *mut c_void, error: *mut c_void, first: i32, ...) -> i32;
    fn dbus_message_unref(message: *mut c_void);
    fn dbus_message_iter_init_append(message: *mut c_void, iter: *mut DbusIter);
    fn dbus_message_iter_open_container(
        iter: *mut DbusIter,
        kind: i32,
        signature: *const c_char,
        child: *mut DbusIter,
    ) -> i32;
    fn dbus_message_iter_close_container(iter: *mut DbusIter, child: *mut DbusIter) -> i32;
    fn dbus_message_iter_append_basic(iter: *mut DbusIter, kind: i32, value: *const c_void) -> i32;
}
struct Bus(*mut c_void);
impl Bus {
    fn new(kind: i32) -> Result<Self, String> {
        unsafe {
            dbus_threads_init_default();
            let bus = dbus_bus_get_private(kind, ptr::null_mut());
            if bus.is_null() {
                return Err("Session lifecycle bus unavailable".into());
            }
            dbus_connection_set_exit_on_disconnect(bus, 0);
            Ok(Self(bus))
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
struct Message(*mut c_void);
impl Drop for Message {
    fn drop(&mut self) {
        unsafe {
            dbus_message_unref(self.0);
        }
    }
}
unsafe fn text(pointer: *const c_char) -> String {
    if pointer.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }
}
fn request(interface: &CStr, member: &CStr) -> Result<Message, String> {
    unsafe {
        let message = dbus_message_new_method_call(
            c"org.freedesktop.DBus".as_ptr(),
            c"/org/freedesktop/DBus".as_ptr(),
            interface.as_ptr(),
            member.as_ptr(),
        );
        if message.is_null() {
            Err("Cannot allocate lifecycle request".into())
        } else {
            Ok(Message(message))
        }
    }
}
fn reply(bus: &Bus, request: &Message) -> Result<Message, String> {
    unsafe {
        let result =
            dbus_connection_send_with_reply_and_block(bus.0, request.0, 2000, ptr::null_mut());
        if result.is_null() {
            return Err("Lifecycle bus request failed".into());
        }
        let result = Message(result);
        if dbus_message_get_type(result.0) == 3 {
            return Err("Lifecycle bus request denied".into());
        }
        Ok(result)
    }
}

fn owner_departed(owner: &str, name: &str, old: &str, new: &str) -> bool {
    name == "org.kde.KWin" && !owner.is_empty() && old == owner && new != owner
}
pub(super) struct DesktopWatch {
    bus: Bus,
    owner: String,
    ended: bool,
}
impl DesktopWatch {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let bus = Bus::new(0)?;
            dbus_bus_add_match(bus.0,c"type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.KWin'".as_ptr(),ptr::null_mut());
            let request = request(c"org.freedesktop.DBus", c"GetNameOwner")?;
            let mut iter = std::mem::zeroed();
            dbus_message_iter_init_append(request.0, &mut iter);
            let name = c"org.kde.KWin".as_ptr();
            if dbus_message_iter_append_basic(
                &mut iter,
                115,
                (&name as *const *const c_char).cast(),
            ) == 0
            {
                return Err("Cannot identify captured compositor".into());
            }
            let result = reply(&bus, &request)?;
            let mut owner = ptr::null::<c_char>();
            if dbus_message_get_args(result.0, ptr::null_mut(), 115, &mut owner, 0) == 0
                || owner.is_null()
            {
                return Err("Captured compositor owner unavailable".into());
            }
            Ok(Self {
                bus,
                owner: text(owner),
                ended: false,
            })
        }
    }
    pub fn ended(&mut self) -> bool {
        unsafe {
            // Bus failure alone is not proof that the desktop logged out.
            if dbus_connection_read_write(self.bus.0, 0) == 0 {
                return self.ended;
            }
            for _ in 0..32 {
                let raw = dbus_connection_pop_message(self.bus.0);
                if raw.is_null() {
                    break;
                }
                let message = Message(raw);
                if dbus_message_is_signal(
                    raw,
                    c"org.freedesktop.DBus".as_ptr(),
                    c"NameOwnerChanged".as_ptr(),
                ) == 0
                {
                    continue;
                }
                let (mut name, mut old, mut new) = (
                    ptr::null::<c_char>(),
                    ptr::null::<c_char>(),
                    ptr::null::<c_char>(),
                );
                if dbus_message_get_args(
                    message.0,
                    ptr::null_mut(),
                    115,
                    &mut name,
                    115,
                    &mut old,
                    115,
                    &mut new,
                    0,
                ) != 0
                {
                    self.ended |= owner_departed(&self.owner, &text(name), &text(old), &text(new));
                }
            }
            self.ended
        }
    }
}

fn matching_switch(uid: u64, expected_uid: u32, path: &str, expected_path: &str) -> bool {
    uid == u64::from(expected_uid)
        && expected_uid >= 1000
        && !expected_path.is_empty()
        && path == expected_path
}
fn switch_monitor() -> Result<Bus, String> {
    unsafe {
        let bus = Bus::new(1)?;
        let request = request(c"org.freedesktop.DBus.Monitoring", c"BecomeMonitor")?;
        let (mut iter, mut array) = (std::mem::zeroed(), std::mem::zeroed());
        dbus_message_iter_init_append(request.0, &mut iter);
        if dbus_message_iter_open_container(&mut iter, 97, c"s".as_ptr(), &mut array) == 0 {
            return Err("Cannot allocate switch-user filter".into());
        }
        let rule=c"type='method_call',destination='org.freedesktop.DisplayManager',interface='org.freedesktop.DisplayManager.Seat',member='SwitchToGreeter'".as_ptr();
        if dbus_message_iter_append_basic(&mut array, 115, (&rule as *const *const c_char).cast())
            == 0
            || dbus_message_iter_close_container(&mut iter, &mut array) == 0
        {
            return Err("Cannot create switch-user filter".into());
        }
        let flags = 0u32;
        if dbus_message_iter_append_basic(&mut iter, 117, (&flags as *const u32).cast()) == 0 {
            return Err("Cannot create switch-user observer".into());
        }
        reply(&bus, &request)?;
        Ok(bus)
    }
}
/// Owned by one authenticated account-broker login; stopped during its cleanup.
pub(super) struct SwitchWatch {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl SwitchWatch {
    pub fn start(user: &str, uid: u32) -> Result<Self, String> {
        let session = Command::new("/usr/bin/loginctl")
            .args(["show-user", &uid.to_string(), "--value", "-p", "Display"])
            .output()
            .map_err(|e| e.to_string())?;
        if !session.status.success() {
            return Err("Cannot identify switch-user session".into());
        }
        let session = String::from_utf8_lossy(&session.stdout);
        let values = super::desktop_environment::seat_environment(session.trim())?;
        let path = values
            .get("XDG_SEAT_PATH")
            .ok_or("No matching display-manager seat to watch")?
            .clone();
        let user = user.to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("fnrdp-switch-user".into())
            .spawn(move || {
                let buses =
                    switch_monitor().and_then(|monitor| Bus::new(1).map(|query| (monitor, query)));
                let (monitor, query) = match buses {
                    Ok(b) => {
                        let _ = tx.send(Ok(()));
                        b
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                while !stopping.load(Ordering::Acquire) {
                    unsafe {
                        if dbus_connection_read_write(monitor.0, 100) == 0 {
                            eprintln!("Switch User observer disconnected");
                            break;
                        }
                        for _ in 0..32 {
                            let raw = dbus_connection_pop_message(monitor.0);
                            if raw.is_null() {
                                break;
                            }
                            let message = Message(raw);
                            if dbus_message_is_method_call(
                                message.0,
                                c"org.freedesktop.DisplayManager.Seat".as_ptr(),
                                c"SwitchToGreeter".as_ptr(),
                            ) == 0
                            {
                                continue;
                            }
                            let sender = dbus_message_get_sender(raw);
                            if sender.is_null() {
                                continue;
                            }
                            let sender_uid =
                                dbus_bus_get_unix_user(query.0, sender, ptr::null_mut()) as u64;
                            if !matching_switch(
                                sender_uid,
                                uid,
                                &text(dbus_message_get_path(raw)),
                                &path,
                            ) {
                                continue;
                            }
                            eprintln!(
                                "Authenticated desktop requested Switch User for account {user}"
                            );
                            let status = Command::new("/usr/bin/systemctl")
                                .args([
                                    "kill",
                                    "--kill-whom=main",
                                    "--signal=USR2",
                                    &format!("fnrdp-host@{user}.service"),
                                ])
                                .status();
                            if !status.is_ok_and(|s| s.success()) {
                                eprintln!("Could not notify RDP host of Switch User");
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let watch = Self {
            stop,
            thread: Some(thread),
        };
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "Switch User observer startup timed out".to_owned())??;
        Ok(watch)
    }
}
impl Drop for SwitchWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_captured_compositor_departure_ends_the_desktop() {
        assert!(owner_departed(":1.7", "org.kde.KWin", ":1.7", ""));
        assert!(owner_departed(":1.7", "org.kde.KWin", ":1.7", ":1.9"));
        for (name, old, new) in [
            ("org.freedesktop.ScreenSaver", ":1.7", ""),
            ("org.kde.KWin", ":1.8", ""),
            ("org.kde.KWin", ":1.7", ":1.7"),
        ] {
            assert!(!owner_departed(":1.7", name, old, new));
        }
        assert!(!owner_departed("", "org.kde.KWin", "", ""));
    }
    #[test]
    fn switch_requests_cannot_disconnect_another_account_or_seat() {
        let path = "/org/freedesktop/DisplayManager/Seat0";
        assert!(matching_switch(1000, 1000, path, path));
        assert!(!matching_switch(1001, 1000, path, path));
        assert!(!matching_switch(0, 1000, path, path));
        assert!(!matching_switch(u64::MAX, 1000, path, path));
        assert!(!matching_switch(
            1000,
            1000,
            "/org/freedesktop/DisplayManager/Seat1",
            path
        ));
        assert!(!matching_switch(1000, 1000, "", ""));
    }
}
